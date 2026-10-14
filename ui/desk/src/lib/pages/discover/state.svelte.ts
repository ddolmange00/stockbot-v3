/**
 * 시장 후보 페이지 상태 — 시장, 러너 후보 목록 거르기, P-09 비교 바구니, 관심종목·검색식 서브탭의 보는 방식.
 * 서버 값이 아니라 보는 방식만 담는다(페이지를 떠났다 와도 유지, 새로고침이면 주소에서 시장만 복원).
 *
 * 주소(§17 "토글은 주소 ?m=kr|us"): 후보 서브탭은 `?m=kr|us` 를 남긴다(히스토리를 늘리지 않음). 행을 누르면 러너 후보 서랍이
 * 열리고 그 서랍이 제 주소(`?d=`)를 남긴다. 다른 쿼리(`fixtures`·`d`)는 건드리지 않는다.
 */
import type { DiscoverMarket } from '../../data/discover';
import { toggleCompare, type FilterSelection } from './view';

function readMarket(): DiscoverMarket | null {
  if (typeof location === 'undefined') return null;
  const m = new URLSearchParams(location.search).get('m');
  return m === 'kr' ? 'KR' : m === 'us' ? 'US' : null;
}

class DiscoverState {
  market = $state<DiscoverMarket>('KR');
  /** 시장마다 따로 거른다(같은 코드라도 다른 시장 목록에 섞이지 않게). */
  filters = $state<Record<DiscoverMarket, FilterSelection>>({ KR: {}, US: {} });
  /** P-09 비교 바구니 — 행 키(시장:러너 후보 id), 최대 3. 두 시장을 섞을 수 있다(키가 제 시장을 들고 있다). */
  compare = $state<string[]>([]);
  /** 관심종목 목록에서 고른 행(시장:종목). */
  watchSelected = $state<string | null>(null);
  watchMarket = $state<'all' | DiscoverMarket>('all');
  watchInactive = $state(false);
  screenerMarket = $state<DiscoverMarket>('KR');

  /** 후보 서브탭에 들어올 때 주소의 시장을 읽는다(없으면 지금 상태 그대로). */
  fromUrl(): void {
    const m = readMarket();
    if (m) this.market = m;
  }

  /** 지금 시장을 주소에 남긴다(히스토리를 늘리지 않음). 옛 정보 카드 주소의 `sel` 은 걷어 낸다. */
  toUrl(): void {
    if (typeof location === 'undefined') return;
    const params = new URLSearchParams(location.search);
    params.set('m', this.market.toLowerCase());
    params.delete('sel');
    const qs = params.toString();
    const next = `${location.pathname}${qs ? `?${qs}` : ''}`;
    if (next !== `${location.pathname}${location.search}`) history.replaceState(history.state, '', next);
  }

  setMarket(market: DiscoverMarket): void {
    this.market = market;
    this.toUrl();
  }

  toggleCompare(key: string): void {
    this.compare = toggleCompare(this.compare, key);
  }
}

export const discoverState = new DiscoverState();
