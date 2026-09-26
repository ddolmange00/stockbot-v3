/**
 * 시장 후보 페이지 상태 — [국장 · 미장] 토글, 면 필터, [표 | 레이더], P-09 비교 바구니.
 * 서버 값이 아니라 보는 방식만 담는다(페이지를 떠났다 와도 유지, 새로고침이면 기본값).
 */
import type { DiscoverMarket } from '../../data/discover';
import { toggleCompare, type FacetSelection } from './view';

class DiscoverState {
  market = $state<DiscoverMarket>('KR');
  view = $state<'table' | 'radar'>('table');
  /** 시장마다 따로 거른다(같은 코드라도 다른 시장 목록에 섞이지 않게). */
  filters = $state<Record<DiscoverMarket, FacetSelection>>({ KR: {}, US: {} });
  /** P-09 비교 바구니 — 행 키(시장:종목:순위), 최대 3. 두 시장을 섞을 수 있다(행이 제 시장을 들고 있다). */
  compare = $state<string[]>([]);
  /** 관심종목 목록에서 고른 행(시장:종목). */
  watchSelected = $state<string | null>(null);
  watchMarket = $state<'all' | DiscoverMarket>('all');
  watchInactive = $state(false);
  screenerMarket = $state<DiscoverMarket>('KR');

  toggleCompare(key: string): void {
    this.compare = toggleCompare(this.compare, key);
  }
}

export const discoverState = new DiscoverState();
