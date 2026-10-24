/**
 * AI 진입 조언(FIX-1025 E15, 정민님 2026-10-25) — 연 종목 하나의 `ui.entry_opinion.v1` 을 받고, [AI 진입 조언 받기]로 한 번 요청하고,
 * 끝날 때까지 따라간다. 리포트 트래커(`report.svelte.ts`)와 같은 규칙:
 *
 * - 저절로 요청하지 않는다: 돈이 드는 외부 호출이라 사람이 누를 때만 보낸다. 조회(GET)는 돈이 들지 않는다.
 * - 대기·진행 중이면 `POLL_MS` 마다 다시 묻는다(보이지 않는 탭은 쉼). 묻기 실패는 지수 백오프 — 요청 실패가 아니다.
 * - 이번 달 한도($200)에 닿았으면 서버가 남은 한도와 함께 거절한다 — 화면은 그 문장을 그대로 보인다.
 * - FIXTURE(예제) 모드에서는 묻지도 보내지도 않는다.
 */
import { desk } from '../../../data/client.svelte';
import { activeRequest, fetchEntryOpinion, requestEntryOpinion, type EntryOpinionData, type RequestError } from '../../../data/companyReport';
import { backoffDelay } from '../../../data/protocol';

/** 진행 중 다시 묻는 간격 — 조언은 호출 한 번(수십 초)이라 리포트보다 짧게 묻지 않아도 된다. */
export const POLL_MS = 4_000;

export class OpinionTracker {
  data = $state.raw<EntryOpinionData | null>(null);
  /** 마지막 조회(GET)의 실패 — 값이 있으면 직전 값은 그대로 둔다. */
  error = $state.raw<RequestError | null>(null);
  /** 이 화면이 보낸 요청(POST)이 거절·실패한 원인(서버 문장 그대로). */
  postError = $state.raw<RequestError | null>(null);
  pending = $state(false);
  busy = $state(false);
  since = $state<number | null>(null);
  private market: 'KR' | 'US' | null = null;
  private symbol: string | null = null;
  private seq = 0;
  private failures = 0;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private disposed = false;

  /** 종목을 바꾼다 — 같은 종목이면 아무것도 하지 않는다. */
  set(market: 'KR' | 'US' | null, symbol: string | null): void {
    if (this.disposed || (market === this.market && symbol === this.symbol)) return;
    this.stop();
    this.market = market;
    this.symbol = symbol;
    this.data = null;
    this.error = null;
    this.postError = null;
    this.busy = false;
    this.pending = false;
    this.since = null;
    this.failures = 0;
    if (!market || !symbol || desk.fixture) return;
    void this.load();
  }

  refresh(): void {
    if (this.disposed || !this.market || !this.symbol || desk.fixture) return;
    this.stop();
    void this.load();
  }

  dispose(): void {
    this.disposed = true;
    this.stop();
  }

  private stop(): void {
    this.seq++;
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
  }

  private schedule(): void {
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
    if (this.disposed || activeRequest(this.data) === null) return;
    const seq = this.seq;
    const delay = this.failures > 0 ? backoffDelay(this.failures) : POLL_MS;
    this.timer = setTimeout(() => {
      if (seq !== this.seq) return;
      if (document.visibilityState === 'hidden') return this.schedule();
      void this.load();
    }, delay);
  }

  private async load(): Promise<void> {
    const seq = this.seq;
    const { market, symbol } = this;
    if (!market || !symbol) return;
    this.pending = true;
    this.since = Date.now();
    const got = await fetchEntryOpinion(market, symbol);
    if (seq !== this.seq) return;
    this.pending = false;
    this.since = null;
    if (!got.ok) {
      this.error = got.error;
      this.failures++;
      this.schedule();
      return;
    }
    this.error = null;
    this.failures = 0;
    this.data = got.value.data;
    this.schedule();
  }

  /** 조언을 요청한다. 서버가 같은 종목의 진행 중 요청에 합친다(MERGED), 같은 사실이면 지난 조언을 다시 쓴다(호출 없음). */
  async ask(): Promise<void> {
    const { market, symbol } = this;
    if (this.disposed || !market || !symbol || this.busy || desk.fixture) return;
    const token = this.data?.csrf_token ?? null;
    if (token === null) {
      this.postError = { status: 0, code: 'TOKEN_REFUSED', message: this.data?.blank_reason ?? '요청 토큰을 받지 못함 — 새로 고친 뒤 다시' };
      return;
    }
    const seq = this.seq;
    this.busy = true;
    try {
      const got = await requestEntryOpinion(market, symbol, token);
      if (seq !== this.seq) return;
      if (got.ok) {
        this.postError = null;
        this.error = null;
        this.failures = 0;
        this.data = got.value.data;
      } else {
        this.postError = got.error;
      }
    } finally {
      if (seq === this.seq) this.busy = false;
    }
    if (seq === this.seq) this.schedule();
  }
}
