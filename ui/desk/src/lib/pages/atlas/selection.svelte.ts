/**
 * 지도·자료실 선택 상태 — 시장 지도에서 고른 종목을 관계망 서브탭이 이어받는다(서브탭을 오가도 남는다).
 * 화면 상태일 뿐 값이 아니다(종목·시장은 서버 행에서 온 그대로).
 */
import type { AtlasMarket } from '../../data/atlas';

class AtlasSelection {
  /** 지금 보는 시장 — 지도는 이 시장 하나만 받는다(§11 페이지당 300KB). */
  market = $state<AtlasMarket>('KR');
  /** 고른 종목 코드(없으면 null). */
  code = $state<string | null>(null);

  pick(market: AtlasMarket, code: string | null): void {
    this.market = market;
    this.code = code;
  }
}

export const atlasSelection = new AtlasSelection();
