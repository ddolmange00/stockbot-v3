/**
 * 자동매매 › 후보의 후보 장부(`ui.ai_selection.v1`) 한 벌 — 판 맨 위 진행 단계(장부가 센 단계별 종목 수)와 후보 표(CandidatesTab)가 같은
 * 답 하나를 읽는다(두 번 묻지 않는다 — 한 화면에서 "후보" 수가 두 원천에서 오지 않게, 11-01 화면 검수). 읽기 = 요청 때 한 번 · 분마다
 * (MarketDesk 가 박자를 준다), 값은 서버 답 그대로.
 *
 * O-23(정민님 2026-11-04 08:00 — 설치 직후 "후보 장부를 받지 못함 · 응답 없음"): 기다리는 동안의 상태를 쥔다 — 나간 요청(`pending`),
 * 좋은 답을 기다리기 시작한 시각(`waitingSince` — "읽는 중 · n초" · "서버 응답 지연 — n초째"), 실패하면 자동 재시도(5 · 10 · 15초 뒤,
 * 서버가 느린 까닭이 장부를 만드는 중이라 곧바로 다시 묻지 않는다), 답의 ATR 장부가 아직 만드는 중(`atr_book` `BUILDING`)이면 5초 뒤
 * 다시 읽는다(장부가 생기면 1분을 기다리지 않고 후보 수가 선다). 같은 시장 · 세션의 요청이 나가 있으면 박자가 새 요청을 겹치지 않는다.
 */
import { requestRuntime } from '../../data/client.svelte';
import type { AiSelectionData } from '../../data/aiSelection';
import type { FetchError } from '../../data/protocol';
import type { RuntimeMarket } from '../../data/runtime';

/** 실패 뒤 다시 묻는 간격(연속 실패 순서대로, 끝 값이 상한). */
export const RETRY_DELAYS_MS = [5_000, 10_000, 15_000] as const;
/** ATR 장부를 만드는 중인 답 뒤 다시 읽는 간격. */
export const BUILDING_POLL_MS = 5_000;

export class AiSelectionFeed {
  /** 마지막으로 받은 답(그 시장 것만) — 아직 없으면 null. */
  data = $state.raw<AiSelectionData | null>(null);
  /** 마지막 요청의 오류 — 직전 답이 있으면 그 값은 그대로 둔다. */
  error = $state<FetchError | null>(null);
  /** 받은 답의 스냅샷 id(상세 칸이 다시 읽을 때를 안다). */
  generated = $state('');
  /** 고른 세션 — null = 서버 기본(시장 현지 날짜의 세션 — 장이 끝나도 자정까지 오늘 세션, 11-03 정민님). 지난 · 다음 세션은 링크로 고른다(11-02). */
  session = $state<string | null>(null);
  /** 요청이 나가 있는지. */
  pending = $state(false);
  /** 좋은 답을 기다리기 시작한 시각(이번 연속 대기의 첫 요청, ms) — 답을 받으면 null. */
  waitingSince = $state<number | null>(null);
  /** 자동 재시도 · 다시 읽기 예약 시각(ms). */
  retryAt = $state<number | null>(null);
  #seq = 0;
  #failures = 0;
  #timer: ReturnType<typeof setTimeout> | null = null;
  /** 나가 있는 요청의 (시장, 세션). */
  #inFlight: string | null = null;
  /** `waitingSince` 가 기다리는 (시장, 세션). */
  #waitKey: string | null = null;
  readonly #market: () => RuntimeMarket;

  constructor(market: () => RuntimeMarket) {
    this.#market = market;
    // 주소 `?s=YYYY-MM-DD` 의 세션으로 시작한다(고른 세션은 주소에 남는다 — 묶음 `?g=` 와 같이).
    const fromUrl = typeof location === 'undefined' ? null : new URLSearchParams(location.search).get('s');
    if (fromUrl && /^\d{4}-\d{2}-\d{2}$/.test(fromUrl)) {
      this.session = fromUrl;
      this.#sessionMarket = market();
    }
  }

  /** 세션을 바꿔 읽는다(null = 서버 기본으로 돌아감) — 주소 `?s=` 도 같이(히스토리는 늘리지 않음). */
  show = (session: string | null): void => {
    this.session = session;
    this.#sessionMarket = this.#market();
    if (typeof location !== 'undefined') {
      const params = new URLSearchParams(location.search);
      if (session) params.set('s', session);
      else params.delete('s');
      const query = params.toString();
      history.replaceState(history.state, '', `${location.pathname}${query ? `?${query}` : ''}`);
    }
    this.load();
  };

  /** 고른 세션의 시장 — 시장을 바꾸면 서버 기본으로 돌아간다. */
  #sessionMarket: RuntimeMarket | null = null;

  /** 예약한 재시도 · 다시 읽기를 거둔다(판이 내려갈 때도). */
  stop = (): void => {
    if (this.#timer !== null) clearTimeout(this.#timer);
    this.#timer = null;
    this.retryAt = null;
  };

  #later(ms: number): void {
    this.stop();
    this.retryAt = Date.now() + ms;
    this.#timer = setTimeout(() => {
      this.#timer = null;
      this.retryAt = null;
      this.load();
    }, ms);
  }

  /**
   * 한 번 읽는다 — 늦게 온 옛 답은 버린다. 같은 시장 · 세션의 요청이 이미 나가 있으면 겹쳐 묻지 않는다(그 답을 기다린다 — 느린 서버에
   * 박자마다 새 요청을 얹어 앞 요청의 답을 버리던 것을 막는다).
   */
  load = (): void => {
    const m = this.#market();
    if (this.session !== null && this.#sessionMarket !== m) this.session = null;
    const session = this.session;
    const key = `${m}|${session ?? ''}`;
    if (this.pending && this.#inFlight === key) return;
    this.stop();
    const mine = ++this.#seq;
    this.pending = true;
    this.#inFlight = key;
    if (this.waitingSince === null || this.#waitKey !== key) this.waitingSince = Date.now();
    this.#waitKey = key;
    void requestRuntime({ kind: 'aiSelection', market: m, ...(session ? { session } : {}) }).then((outcome) => {
      if (mine !== this.#seq) return;
      this.pending = false;
      this.#inFlight = null;
      if (outcome.kind === 'error') {
        this.error = outcome.error;
        this.#failures += 1;
        this.#later(RETRY_DELAYS_MS[Math.min(this.#failures, RETRY_DELAYS_MS.length) - 1]);
        return;
      }
      this.error = null;
      this.#failures = 0;
      this.waitingSince = null;
      if (outcome.env.schema === 'ui.ai_selection.v1' && outcome.env.data.market === m) {
        this.data = outcome.env.data;
        this.generated = outcome.env.snapshot_id;
        if (outcome.env.data.atr_book?.status === 'BUILDING') this.#later(BUILDING_POLL_MS);
      }
    });
  };
}
