/**
 * 펀드 · ETF 분기 섹터 포지셔닝(N-PORT, `ui.nport_sector_flow.v1`, plan/UI.md §26.4 · 26.5) — 시장마다 한 벌. 흐름 지도의 축, 그 섹터
 * 상세, 브리핑 섹터 모달이 같은 응답을 나눠 읽는다(한 번 받은 것을 다시 묻지 않음, [다시 시도]만 다시 묻는다). 값은 8f 가 N-PORT 실행 뒤
 * 계산해 둔 표 그대로 — 화면은 고르고 놓을 뿐이다. 국장은 원천(ETF 보유의 섹터 노출 · 투자자별 순매수 섹터 합)이 들어오기 전 묻지 않는다.
 */
import { requestFundPositioning } from './client.svelte';
import type { NportSectorFlowEnvelope } from './nport';
import type { FetchError } from './protocol';

export interface FundPositioningSlot {
  env: NportSectorFlowEnvelope | null;
  error: FetchError | null;
  pending: boolean;
  since: number | null;
}

const EMPTY: FundPositioningSlot = { env: null, error: null, pending: false, since: null };

class FundPositioningStore {
  slots = $state<Record<'KR' | 'US', FundPositioningSlot>>({ KR: EMPTY, US: EMPTY });

  /** 그 시장의 지금 칸. */
  slot(market: 'KR' | 'US'): FundPositioningSlot {
    return this.slots[market];
  }

  /** 아직 받지 않았으면 한 번 묻는다(받는 중이거나 받았으면 아무것도 하지 않는다). */
  need(market: 'KR' | 'US'): void {
    const s = this.slots[market];
    if (s.env || s.pending || s.error) return;
    void this.load(market);
  }

  /** 다시 묻는다(실패 뒤 [다시 시도]). */
  reload(market: 'KR' | 'US'): void {
    if (this.slots[market].pending) return;
    void this.load(market);
  }

  private async load(market: 'KR' | 'US'): Promise<void> {
    this.slots[market] = { ...this.slots[market], pending: true, since: Date.now() };
    const outcome = await requestFundPositioning(market);
    this.slots[market] =
      outcome.kind === 'ready'
        ? { env: outcome.env, error: null, pending: false, since: null }
        : { env: this.slots[market].env, error: outcome.error, pending: false, since: null };
  }
}

export const fundPositioning = new FundPositioningStore();
