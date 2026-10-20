/**
 * 세 목록(`ui.lists.v1`) 조회 — 시장마다 한 벌, 그 목록을 그리는 서브탭이 열려 있는 동안만 1분마다 다시 읽는다(러너가 목록을 1분마다
 * 게시 — `composition/candidate_lists.rs` `LISTS_INTERVAL_NS`). 값은 서버 것 그대로 들고만 있다.
 *
 * 2026-10-21: `follow` · `ensure` · `load` 는 `$effect` 안에서 불린다 — 동기 구간이 `loading` · `env` 를 읽고 `loading` 을 쓰면 부른 효과가
 * 제 쓰기에 다시 깨어 끝없이 돈다(자동매매 셋업 화면이 몇 분에 /api/v1/lists 48만 번, Edge 렌더러 6.6 GB). 세 함수의 동기 구간은 추적 밖
 * (`untrack`)에서 읽고 쓴다 — 부른 효과는 시장 값에만 묶인다.
 */
import { untrack } from 'svelte';
import { fetchLists, type ListsEnvelope } from '../../data/lists';

const REFRESH_MS = 60_000;
type Market = 'KR' | 'US';

class ListsQuery {
  env = $state.raw<Record<Market, ListsEnvelope | null>>({ KR: null, US: null });
  error = $state<Record<Market, string | null>>({ KR: null, US: null });
  loading = $state<Record<Market, boolean>>({ KR: false, US: false });
  #seq: Record<Market, number> = { KR: 0, US: 0 };

  /** 한 번 읽는다(같은 시장의 앞선 요청 답은 버린다). */
  async load(market: Market): Promise<void> {
    const mine = untrack(() => {
      this.loading = { ...this.loading, [market]: true };
      return ++this.#seq[market];
    });
    const got = await fetchLists(market);
    if (mine !== this.#seq[market]) return;
    this.loading = { ...this.loading, [market]: false };
    if (got.ok) {
      this.env = { ...this.env, [market]: got.value };
      this.error = { ...this.error, [market]: null };
    } else {
      this.error = { ...this.error, [market]: `${got.error.message}${got.error.code ? ` (${got.error.status})` : ''}` };
    }
  }

  /**
   * 한 번 필요할 때(후보 서랍 등) — 받은 답이 `maxAgeMs` 안이거나 이미 받는 중이면 다시 묻지 않는다. 받은 시각은 응답의 `generated_at`.
   */
  ensure(market: Market, maxAgeMs = REFRESH_MS): void {
    untrack(() => {
      if (this.loading[market]) return;
      const at = this.env[market]?.generated_at;
      if (at && Date.now() - Date.parse(at) < maxAgeMs) return;
      void this.load(market);
    });
  }

  /** 서브탭이 열려 있는 동안 — 지금 읽고 1분마다. 돌려준 함수가 멈춘다. */
  follow(market: Market): () => void {
    untrack(() => void this.load(market));
    const timer = setInterval(() => void this.load(market), REFRESH_MS);
    return () => clearInterval(timer);
  }
}

export const listsQuery = new ListsQuery();
