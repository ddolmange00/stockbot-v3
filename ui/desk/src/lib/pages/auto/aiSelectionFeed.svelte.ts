/**
 * 자동매매 › 후보의 후보 장부(`ui.ai_selection.v1`) 한 벌 — 판 맨 위 진행 단계(장부가 센 단계별 종목 수)와 후보 표(CandidatesTab)가 같은
 * 답 하나를 읽는다(두 번 묻지 않는다 — 한 화면에서 "후보" 수가 두 원천에서 오지 않게, 11-01 화면 검수). 읽기 = 요청 때 한 번 · 분마다
 * (MarketDesk 가 박자를 준다), 값은 서버 답 그대로.
 */
import { requestRuntime } from '../../data/client.svelte';
import type { AiSelectionData } from '../../data/aiSelection';
import type { FetchError } from '../../data/protocol';
import type { RuntimeMarket } from '../../data/runtime';

export class AiSelectionFeed {
  /** 마지막으로 받은 답(그 시장 것만) — 아직 없으면 null. */
  data = $state.raw<AiSelectionData | null>(null);
  /** 마지막 요청의 오류 — 직전 답이 있으면 그 값은 그대로 둔다. */
  error = $state<FetchError | null>(null);
  /** 받은 답의 스냅샷 id(상세 칸이 다시 읽을 때를 안다). */
  generated = $state('');
  #seq = 0;
  readonly #market: () => RuntimeMarket;

  constructor(market: () => RuntimeMarket) {
    this.#market = market;
  }

  /** 한 번 읽는다 — 늦게 온 옛 답은 버린다. */
  load = (): void => {
    const mine = ++this.#seq;
    const m = this.#market();
    void requestRuntime({ kind: 'aiSelection', market: m }).then((outcome) => {
      if (mine !== this.#seq) return;
      if (outcome.kind === 'error') {
        this.error = outcome.error;
        return;
      }
      this.error = null;
      if (outcome.env.schema === 'ui.ai_selection.v1' && outcome.env.data.market === m) {
        this.data = outcome.env.data;
        this.generated = outcome.env.snapshot_id;
      }
    });
  };
}
