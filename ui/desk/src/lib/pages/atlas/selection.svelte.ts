/**
 * 지도·자료실 선택 상태 — 시장 지도에서 고른 종목을 관계망 서브탭이 이어받는다(서브탭을 오가도 남는다).
 * 화면 상태일 뿐 값이 아니다(종목·시장은 서버 행에서 온 그대로).
 *
 * 관계망(§21.2)은 **선택**(카드가 보이는 것)과 **카메라 요청**(`focus` — 검색·지도의 [관계망에서 보기]·종목분석 진입)을
 * 따로 든다. 캔버스 클릭은 선택만 바꾸고 카메라는 그대로다.
 */
import type { AtlasMarket } from '../../data/atlas';
import type { ColorBasis, Scope, SelKey } from './constellation';

class AtlasSelection {
  /** 지금 보는 시장 — 지도는 이 시장 하나만 받는다(§11 페이지당 300KB). */
  market = $state<AtlasMarket>('KR');
  /** 지도에서 고른 종목 코드(없으면 null). */
  code = $state<string | null>(null);
  /** 관계망 선택(이름으로 — 시장 범위를 바꿔도 남는다). */
  sel = $state<SelKey>(null);
  /** 관계망 카메라 요청(값이 바뀔 때마다 한 번). */
  focus = $state<{ key: SelKey; seq: number } | null>(null);
  /** 관계망 시장 범위 · 상대강도 창(세션) · 색 기준 · 다른 섹터 걸침 선. */
  scope = $state<Scope>('both');
  window = $state<number>(20);
  basis = $state<ColorBasis>('sector');
  showSpans = $state(false);
  private seq = 0;

  /** 지도 선택 — 관계망도 그 종목을 선택하고 그 분야로 카메라를 옮긴다(지도의 [관계망에서 보기]). */
  pick(market: AtlasMarket, code: string | null): void {
    this.market = market;
    this.code = code;
    if (code !== null) this.lookAt({ kind: 'node', market, code });
  }

  /** 선택 + 카메라 요청(검색 결과 · 다른 화면에서 들어올 때). */
  lookAt(key: SelKey): void {
    this.sel = key;
    this.seq += 1;
    this.focus = { key, seq: this.seq };
  }
}

export const atlasSelection = new AtlasSelection();
