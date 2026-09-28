/**
 * 종목 종합 전망(§19.2) — 연 종목 하나의 `ui.instrument_outlook.v1` 을 받고, 이 사실 묶음의 AI 요약이 없으면 한 번 요청하고,
 * 만들어질 때까지 따라간다.
 *
 * - 저절로 요청하는 조건: 서버 요약 상태가 NONE(이 묶음은 아직 요청 전) · 토큰이 있음 · 이 세션에서 같은 묶음(digest)을 요청한
 *   적 없음. 실패(FAILED · LLM_UNAVAILABLE)는 저절로 다시 보내지 않는다 — 사유를 보이고 [다시 요청]을 기다린다.
 * - 대기·생성 중이면 몇 초마다 다시 묻는다(보이지 않는 탭은 쉼). 같은 lake 세대면 서버 계산은 캐시(수십 ms).
 * - `autoSummary: false`(후보 카드·빠른 보기의 한 줄)는 묻기만 하고 요약을 요청하지 않는다.
 * - FIXTURE(예제) 모드에서는 묻지도 보내지도 않는다.
 */
import { desk } from '../../data/client.svelte';
import { fetchOutlook, postOutlookSummary, type OutlookData, type RequestError } from '../../data/outlook';

const asked = new Set<string>();
const POLL_MS = 3_000;
/** 종목 → 마지막 전망과 받은 시각. 이보다 최근이면 같은 종목을 다시 열어도 묻지 않는다(같은 lake 세대 — 요약이 생성 중이면 따라가기만). */
const recent = new Map<string, { data: OutlookData; at: number }>();
const FRESH_MS = 30_000;

export function summaryActive(d: OutlookData | null): boolean {
  const s = d?.summary.status;
  return s === 'QUEUED' || s === 'RUNNING';
}

export class OutlookTracker {
  data = $state.raw<OutlookData | null>(null);
  error = $state.raw<RequestError | null>(null);
  postError = $state.raw<string | null>(null);
  pending = $state(false);
  busy = $state(false);
  /** 전망 요청을 보낸 시각(받는 중일 때) — 진행 줄의 경과 시간. */
  since = $state<number | null>(null);
  /** AI 요약이 대기·생성 중이 된 시각(이 화면이 본 첫 시각 또는 요청을 보낸 시각). */
  summarySince = $state<number | null>(null);
  private market: 'KR' | 'US' | null = null;
  private symbol: string | null = null;
  private seq = 0;
  private timer: ReturnType<typeof setTimeout> | null = null;

  constructor(private readonly autoSummary: boolean) {}

  set(market: 'KR' | 'US' | null, symbol: string | null): void {
    if (market === this.market && symbol === this.symbol) return;
    this.stop();
    this.market = market;
    this.symbol = symbol;
    this.data = null;
    this.error = null;
    this.postError = null;
    this.busy = false;
    this.since = null;
    this.summarySince = null;
    if (!market || !symbol || desk.fixture) return;
    const hit = recent.get(`${market}:${symbol}`);
    if (hit && Date.now() - hit.at < FRESH_MS) {
      this.accept(hit.data, true);
      this.schedule();
      return;
    }
    void this.refresh(true);
  }

  stop(): void {
    this.seq++;
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
  }

  retry(): void {
    void this.refresh(false);
  }

  /** 새 값 — 요약이 대기·생성 중이 된 첫 시각을 잡고, 끝나면 지운다. */
  private accept(next: OutlookData, cached = false): void {
    this.data = next;
    if (!cached && this.market && this.symbol) recent.set(`${this.market}:${this.symbol}`, { data: next, at: Date.now() });
    if (summaryActive(next)) this.summarySince ??= Date.now();
    else if (!this.busy) this.summarySince = null;
  }

  private schedule(): void {
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
    if (!summaryActive(this.data)) return;
    const seq = this.seq;
    this.timer = setTimeout(() => {
      if (seq !== this.seq) return;
      if (document.visibilityState === 'hidden') return this.schedule();
      void this.refresh(false);
    }, POLL_MS);
  }

  private async refresh(auto: boolean): Promise<void> {
    const seq = this.seq;
    const { market, symbol } = this;
    if (!market || !symbol) return;
    this.pending = true;
    this.since = Date.now();
    const got = await fetchOutlook(market, symbol);
    if (seq !== this.seq) return;
    this.pending = false;
    this.since = null;
    if (!got.ok) {
      this.error = got.error;
      this.schedule();
      return;
    }
    this.error = null;
    const d = got.value.data;
    this.accept(d);
    const key = `${market}:${symbol}:${d.facts_digest}`;
    if (auto && this.autoSummary && d.summary.status === 'NONE' && d.csrf_token && !asked.has(key)) {
      await this.ask();
    } else {
      this.schedule();
    }
  }

  /** 이 사실 묶음의 요약을 요청한다(저절로 또는 [다시 요청]). */
  async ask(): Promise<void> {
    const { market, symbol } = this;
    const d = this.data;
    if (!market || !symbol || !d || this.busy) return;
    asked.add(`${market}:${symbol}:${d.facts_digest}`);
    if (!d.csrf_token) {
      this.postError = '요청 토큰을 받지 못함 — 새로 고친 뒤 다시';
      return;
    }
    const seq = this.seq;
    this.busy = true;
    this.summarySince ??= Date.now();
    try {
      const got = await postOutlookSummary(d.csrf_token, market, symbol);
      if (seq !== this.seq) return;
      if (got.ok) {
        this.postError = null;
        this.accept(got.value.data);
      } else {
        this.postError = got.error.message;
      }
    } finally {
      if (seq === this.seq) this.busy = false;
    }
    if (seq !== this.seq) return;
    if (!summaryActive(this.data)) this.summarySince = null;
    this.schedule();
  }
}
