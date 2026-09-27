/**
 * 시장 후보 페이지 상태 — 시장, 필터 드롭다운, 고른 종목(정보 카드), P-09 비교 바구니.
 * 서버 값이 아니라 보는 방식만 담는다(페이지를 떠났다 와도 유지, 새로고침이면 주소에서 복원).
 *
 * 주소(§17 "토글은 주소 ?m=kr|us", §17.1): 후보 서브탭은 `?m=kr|us` 와 고른 종목 `?sel=<코드>` 를 주소에 남긴다 — 새로고침·공유 시
 * 같은 카드가 열린다(드로어 `?d=` 와 같은 방식, 히스토리를 늘리지 않음). 다른 쿼리(`fixtures`·`d`)는 건드리지 않는다.
 */
import type { DiscoverMarket } from '../../data/discover';
import { toggleCompare, type FacetSelection } from './view';

function readQuery(): { market: DiscoverMarket | null; sel: string | null } {
  if (typeof location === 'undefined') return { market: null, sel: null };
  const params = new URLSearchParams(location.search);
  const m = params.get('m');
  const market = m === 'kr' ? 'KR' : m === 'us' ? 'US' : null;
  const sel = params.get('sel');
  return { market, sel: sel && /^[A-Za-z0-9._-]{1,16}$/.test(sel) ? sel.toUpperCase() : null };
}

class DiscoverState {
  market = $state<DiscoverMarket>('KR');
  /** 시장마다 따로 거른다(같은 코드라도 다른 시장 목록에 섞이지 않게). */
  filters = $state<Record<DiscoverMarket, FacetSelection>>({ KR: {}, US: {} });
  /** 시장마다 고른 종목(정보 카드) — null = 아직 고르지 않음(PC 는 첫 행을 보인다, 폰은 시트를 닫은 상태). */
  selected = $state<Record<DiscoverMarket, string | null>>({ KR: null, US: null });
  /** 폰 전체 화면 시트가 열려 있는가(PC 는 늘 옆 칸에 보인다). */
  sheetOpen = $state(false);
  /** P-09 비교 바구니 — 행 키(시장:종목:순위), 최대 3. 두 시장을 섞을 수 있다(행이 제 시장을 들고 있다). */
  compare = $state<string[]>([]);
  /** 관심종목 목록에서 고른 행(시장:종목). */
  watchSelected = $state<string | null>(null);
  watchMarket = $state<'all' | DiscoverMarket>('all');
  watchInactive = $state(false);
  screenerMarket = $state<DiscoverMarket>('KR');

  /** 후보 서브탭에 들어올 때 주소의 시장·종목을 읽는다(없으면 지금 상태 그대로). */
  fromUrl(): void {
    const q = readQuery();
    if (q.market) this.market = q.market;
    if (q.sel) {
      this.selected = { ...this.selected, [this.market]: q.sel };
      this.sheetOpen = true;
    }
  }

  /** 지금 시장·고른 종목을 주소에 남긴다(히스토리를 늘리지 않음). */
  toUrl(): void {
    if (typeof location === 'undefined') return;
    const params = new URLSearchParams(location.search);
    params.set('m', this.market.toLowerCase());
    const sel = this.selected[this.market];
    if (sel && this.sheetOpenOrWide()) params.set('sel', sel);
    else params.delete('sel');
    const qs = params.toString();
    const next = `${location.pathname}${qs ? `?${qs}` : ''}`;
    if (next !== `${location.pathname}${location.search}`) history.replaceState(history.state, '', next);
  }

  private sheetOpenOrWide(): boolean {
    return this.sheetOpen || (typeof matchMedia !== 'undefined' && matchMedia('(min-width: 1100px)').matches);
  }

  select(symbol: string): void {
    this.selected = { ...this.selected, [this.market]: symbol };
    this.sheetOpen = true;
    this.toUrl();
  }

  closeSheet(): void {
    this.sheetOpen = false;
    this.toUrl();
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
