/**
 * `ui.runtime_observations.v1` 를 화면 여러 곳(러너 관측 구획 · 자동매매 스위치의 하루 손실 한도 줄)이 같이 쓰는 상태 — 시장마다
 * 한 번 받아 나눈다(관측 파일은 하루 수십 MB 라 화면마다 따로 묻지 않는다). 쓰는 화면이 하나라도 열려 있는 동안 1분 박자로 다시 받는다.
 * 실패하면 지난 판독을 지금처럼 남기지 않는다(data = null, 오류를 그대로).
 */
import { requestRuntime } from './client.svelte';
import type { ObservationsData } from './observations';
import type { FetchError } from './protocol';
import type { RuntimeMarket } from './runtime';

export interface ObservationsSlot {
  data: ObservationsData | null;
  error: FetchError | null;
  pending: boolean;
}

const REFRESH_MS = 60_000;
const EMPTY: ObservationsSlot = { data: null, error: null, pending: false };

class ObservationsDesk {
  slots = $state.raw<Record<RuntimeMarket, ObservationsSlot>>({ KR: EMPTY, US: EMPTY });
  // 반응 상태가 아닌 일반 값 — `demand` 를 부르는 효과가 이것을 읽어도 다시 돌지 않는다.
  private owners: Record<RuntimeMarket, Set<string>> = { KR: new Set(), US: new Set() };
  private timers: Partial<Record<RuntimeMarket, ReturnType<typeof setInterval>>> = {};
  private seq: Record<RuntimeMarket, number> = { KR: 0, US: 0 };
  private lastAt: Record<RuntimeMarket, number> = { KR: 0, US: 0 };

  /** 쓰는 화면이 열릴 때 부른다. 돌려준 함수로 놓는다($effect 정리). */
  demand(owner: string, market: RuntimeMarket): () => void {
    this.owners[market].add(owner);
    if (Date.now() - this.lastAt[market] >= REFRESH_MS) this.load(market);
    if (this.timers[market] === undefined) this.timers[market] = setInterval(() => this.load(market), REFRESH_MS);
    return () => {
      this.owners[market].delete(owner);
      if (this.owners[market].size === 0 && this.timers[market] !== undefined) {
        clearInterval(this.timers[market]);
        delete this.timers[market];
      }
    };
  }

  private set(market: RuntimeMarket, slot: ObservationsSlot): void {
    this.slots = { ...this.slots, [market]: slot };
  }

  load(market: RuntimeMarket): void {
    const mine = ++this.seq[market];
    this.lastAt[market] = Date.now();
    this.set(market, { ...this.slots[market], pending: true });
    void requestRuntime({ kind: 'observations', market }).then((outcome) => {
      if (mine !== this.seq[market]) return;
      if (outcome.kind === 'error') {
        this.set(market, { data: null, error: outcome.error, pending: false });
        return;
      }
      const env = outcome.env;
      const data = env.schema === 'ui.runtime_observations.v1' && env.data.market === market ? env.data : this.slots[market].data;
      this.set(market, { data, error: null, pending: false });
    });
  }
}

export const observationsDesk = new ObservationsDesk();
