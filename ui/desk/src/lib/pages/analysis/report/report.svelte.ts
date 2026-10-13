/**
 * 종목분석 기업 리포트(plan/impl/COMPANY-REPORT.md §6) — 연 종목 하나의 `ui.company_report.v1` 을 받고, [리포트 받기]·[갱신]·[다시]로
 * 한 번 요청하고, 끝날 때까지 따라간다.
 *
 * - 저절로 요청하지 않는다: 리포트는 돈이 드는 외부 호출이라 사람이 누를 때만 보낸다(종목분석 생성 요청과 다른 점).
 * - 대기·진행 중(QUEUED·BUNDLING·WRITING·CHECKING·REWRITING)이면 `POLL_MS` 마다 다시 묻는다(보이지 않는 탭은 쉼). 작성은 분 단위라
 *   간격을 줄이지 않는다. 묻기가 실패하면 지수 백오프(protocol `backoffDelay`)로 다시 묻는다 — 묻기 실패는 요청 실패가 아니다.
 * - 끝나면(DONE) 같은 응답에 새 리포트가 실려 온다 — 따로 다시 받지 않는다.
 * - FIXTURE(예제) 모드에서는 묻지도 보내지도 않는다.
 */
import { desk } from '../../../data/client.svelte';
import { activeRequest, fetchCompanyReport, requestReport, type ReportModelData, type RequestError } from '../../../data/companyReport';
import { backoffDelay } from '../../../data/protocol';

/** 진행 중 다시 묻는 간격 — 작성은 분 단위(xhigh 사고 + 검사·재작성), 응답에 리포트 본문이 실려 오므로 너무 잦지 않게. */
export const POLL_MS = 5_000;

export class ReportTracker {
  data = $state.raw<ReportModelData | null>(null);
  /** 마지막 조회(GET)의 실패 — 값이 있으면 직전 값은 그대로 둔다. */
  error = $state.raw<RequestError | null>(null);
  /** 이 화면이 보낸 요청(POST)이 거절·실패한 원인(서버 `error_code`·문장 그대로). */
  postError = $state.raw<RequestError | null>(null);
  /** 조회 중. */
  pending = $state(false);
  /** 요청을 보내는 중. */
  busy = $state(false);
  /** 조회를 시작한 시각(받는 중일 때) — 진행 줄의 경과 시간. */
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

  /** 지금 다시 묻는다([다시 확인] · 오류의 [다시 시도]). */
  refresh(): void {
    if (this.disposed || !this.market || !this.symbol || desk.fixture) return;
    this.stop();
    void this.load();
  }

  /** 멈추고 버린다(페이지를 떠날 때). 이후 `set`·`ask` 는 아무것도 하지 않는다. */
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
    if (this.disposed) return;
    // 진행 중인 요청을 따라갈 때만 다시 묻는다(첫 조회 실패는 오류 줄의 [다시 시도]를 기다린다). 묻기 실패 중에는 직전 값이 진행 중이면 계속.
    if (activeRequest(this.data) === null) return;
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
    const got = await fetchCompanyReport(market, symbol);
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

  /** 리포트를 요청한다([리포트 받기] · [갱신] · [다시]). 서버가 같은 종목의 진행 중 요청에 합친다(MERGED). */
  async ask(): Promise<void> {
    const { market, symbol } = this;
    if (this.disposed || !market || !symbol || this.busy || desk.fixture) return;
    const token = this.data?.csrf_token ?? null;
    if (token === null) {
      this.postError = {
        status: 0,
        code: 'TOKEN_REFUSED',
        message: this.data?.blank_reason ?? '요청 토큰을 받지 못함 — 새로 고친 뒤 다시',
      };
      return;
    }
    const seq = this.seq;
    this.busy = true;
    try {
      const got = await requestReport(market, symbol, token);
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
