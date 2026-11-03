/**
 * 시장 지도 선택 상태 — 지금 보는 시장과 지도에서 고른 종목(보기 · 탭을 오가도 남는다). 화면 상태일 뿐 값이 아니다(종목·시장은 서버 행에서
 * 온 그대로). 관계망은 2026-11-03 시장 지도 안으로 들어왔다(`?focus=` — MapTab): 중심은 주소가 정하고, `focus=` 빈 값(옛 관계망 탭 주소)이면
 * 여기 고른 종목(없으면 그 시장 시총 1위)을 가운데에 둔다. 옛 관계망 그림의 카메라 · 시장 범위 · 색 기준 상태는 그 그림과 함께 지웠다.
 */
import type { AtlasMarket } from '../../data/atlas';

class AtlasSelection {
  /** 지금 보는 시장 — 지도는 이 시장 하나만 받는다(§11 페이지당 300KB). */
  market = $state<AtlasMarket>('KR');
  /** 지도에서 고른 종목 코드(없으면 null). */
  code = $state<string | null>(null);

  /** 지도 선택(트리맵 종목 누름 · 관계망 중심 이동). */
  pick(market: AtlasMarket, code: string | null): void {
    this.market = market;
    this.code = code;
  }
}

export const atlasSelection = new AtlasSelection();
