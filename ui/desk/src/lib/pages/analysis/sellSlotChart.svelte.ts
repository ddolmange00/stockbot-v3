/**
 * 종목분석 차트의 매도 자리(T2.5 `ui.sell_slot.v1`, DESK-1018 §4.2 C2) — 차트가 그리는 수량별 손절선(구조 · TP1 절반) · 손절선
 * 가까움 표지 · 걸린 매도 하나의 원천. 주문 창 · 손절선 가까움 알림과 같은 조회 모델(서버 `analysis::sell_slot::read`)을 같은 해석기
 * (`data/sellSlot.ts`)로 읽는다 — 차트용 두 번째 계산은 없다.
 *
 * 보유 로트가 있는 종목에서만 묻는다(§2.2 — 보유 없는 종목은 요청 0). 러너 사실(`ui.runtime_instrument.v1`)과 같은 박자로, 창이 보일
 * 때만 다시 읽는다. 값은 서버 그대로이고 화면은 호가 · 가격을 견주지 않는다.
 */
import { requestJson, type RequestError } from '../../data/http';
import { parseSellSlots, sellSlotPath, type SellSlot, type SellSlotEnvelope } from '../../data/sellSlot';

export class SellSlotTracker {
  env = $state.raw<SellSlotEnvelope | null>(null);
  error = $state.raw<RequestError | null>(null);
  #key: string | null = null;
  #seq = 0;
  #timer: ReturnType<typeof setInterval> | null = null;

  /**
   * 이 종목을 본다 — `held` = 러너 보유 로트가 있음(없으면 묻지 않고 비운다). 같은 종목 · 같은 보유 여부면 아무것도 하지 않는다.
   */
  set(market: string | null, symbol: string | null, held: boolean, everyMs: number): void {
    const key = market && symbol && held ? `${market}/${symbol}` : null;
    if (key === this.#key) return;
    this.#key = key;
    this.stop();
    this.env = null;
    this.error = null;
    if (!market || !symbol || key === null) return;
    this.#load(market, symbol);
    this.#timer = setInterval(() => {
      if (document.visibilityState === 'visible') this.#load(market, symbol);
    }, everyMs);
  }

  /**
   * 이 시장의 보유 종목 전부(기호 없는 읽기 — 자동매매 보유 표의 손절선까지 · 지금 상태, 정민님 10-19 변경 2). `held` = 열린 로트가
   * 있음(없으면 묻지 않고 비운다).
   */
  setMarket(market: string | null, held: boolean, everyMs: number): void {
    const key = market && held ? `${market}/*` : null;
    if (key === this.#key) return;
    this.#key = key;
    this.stop();
    this.env = null;
    this.error = null;
    if (!market || key === null) return;
    this.#load(market, null);
    this.#timer = setInterval(() => {
      if (document.visibilityState === 'visible') this.#load(market, null);
    }, everyMs);
  }

  #load(market: string, symbol: string | null): void {
    const mine = ++this.#seq;
    void requestJson(sellSlotPath(market, symbol), { method: 'GET' }, parseSellSlots).then((got) => {
      if (mine !== this.#seq) return;
      if (got.ok) {
        this.env = got.value;
        this.error = null;
      } else this.error = got.error;
    });
  }

  /** 다시 읽기를 멈추고 받는 중인 답을 버린다. */
  stop(): void {
    if (this.#timer) clearInterval(this.#timer);
    this.#timer = null;
    this.#seq += 1;
  }
}

/**
 * 차트가 그릴 매도 자리 — 러너가 이 시장을 읽을 수 있을 때(`READY`)의 자리들, 아니면 null(옛 서버 · 러너 미지정 · 읽기 실패: 차트는
 * 보유 로트의 손절선을 그대로 그린다 — `levelsOf` 의 대체 경로).
 */
export function chartSlots(env: SellSlotEnvelope | null): readonly SellSlot[] | null {
  return env && env.data.runtime_source.status === 'READY' ? env.data.slots : null;
}
