/**
 * 종목분석 생성 요청(§19.1) — 연 종목 하나의 요청 상태를 서버에 묻고, 필요하면 한 번 요청하고, 끝날 때까지 따라간다.
 *
 * - 저절로 요청하는 조건은 `shouldAutoRequest`(서버 판정 `needs_request` + 이 세션에서 아직 안 함). 같은 종목을 다시 열어도
 *   세션 안에서는 다시 보내지 않는다 — 서버도 대기·진행 중인 요청에 합친다(MERGED).
 * - 대기·진행 중이면 몇 초마다 다시 묻고, 끝나면(DONE) `ondone` 으로 페이지가 분석을 다시 받는다.
 * - FIXTURE(예제) 모드에서는 묻지도 보내지도 않는다.
 */
import { desk } from '../../data/client.svelte';
import { fetchAnalysisRequest, postAnalysisRequest, type AnalysisRequestData } from '../../data/analysisRequest';
import { requestActive, shouldAutoRequest } from './request';

/** 이 세션에서 요청을 보낸 종목(`KR:005930`). */
const asked = new Set<string>();
const POLL_MS = 3_000;

export class AnalysisRequestTracker {
  data = $state.raw<AnalysisRequestData | null>(null);
  /** 이 화면이 보낸 요청이 거절·실패한 사유. */
  postError = $state.raw<string | null>(null);
  busy = $state(false);
  private market: 'KR' | 'US' | null = null;
  private symbol: string | null = null;
  private seq = 0;
  private timer: ReturnType<typeof setTimeout> | null = null;

  constructor(private readonly ondone: () => void) {}

  private get key(): string {
    return `${this.market}:${this.symbol}`;
  }

  /** 종목을 바꾼다 — 같은 종목이면 아무것도 하지 않는다. */
  set(market: 'KR' | 'US' | null, symbol: string | null): void {
    if (market === this.market && symbol === this.symbol) return;
    this.stop();
    this.market = market;
    this.symbol = symbol;
    this.data = null;
    this.postError = null;
    this.busy = false;
    if (!market || !symbol || desk.fixture) return;
    void this.refresh(true);
  }

  /** 멈춘다(페이지를 떠날 때). */
  stop(): void {
    this.seq++;
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
  }

  private schedule(): void {
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
    if (!requestActive(this.data)) return;
    const seq = this.seq;
    this.timer = setTimeout(() => {
      if (seq !== this.seq) return;
      if (document.visibilityState === 'hidden') return this.schedule();
      void this.refresh(false);
    }, POLL_MS);
  }

  private accept(next: AnalysisRequestData): void {
    const wasActive = requestActive(this.data);
    this.data = next;
    if (wasActive && next.request?.state === 'DONE') this.ondone();
  }

  private async refresh(auto: boolean): Promise<void> {
    const seq = this.seq;
    const { market, symbol } = this;
    if (!market || !symbol) return;
    const got = await fetchAnalysisRequest(market, symbol);
    if (seq !== this.seq) return;
    if (!got.ok) {
      // 묻기 실패는 요청 실패가 아니다 — 대기 중이던 요청이면 다음 박자에 다시 묻는다.
      this.schedule();
      return;
    }
    this.accept(got.value.data);
    if (auto && shouldAutoRequest(this.data, asked.has(this.key))) await this.ask();
    else this.schedule();
  }

  /** 요청을 보낸다([다시 요청] 또는 저절로). */
  async ask(): Promise<void> {
    const { market, symbol } = this;
    if (!market || !symbol || this.busy) return;
    const token = this.data?.csrf_token ?? null;
    asked.add(this.key);
    if (token === null) {
      this.postError = this.data?.blank_reason ?? '요청 토큰을 받지 못함 — 새로 고친 뒤 다시';
      return;
    }
    const seq = this.seq;
    this.busy = true;
    try {
      const got = await postAnalysisRequest(token, market, symbol);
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
    this.schedule();
  }
}
