/**
 * 지도·자료실 선택 상태 — 시장 지도에서 고른 종목을 관계망 서브탭이 이어받는다(서브탭을 오가도 남는다).
 * 화면 상태일 뿐 값이 아니다(종목·시장은 서버 행에서 온 그대로).
 *
 * 관계망(§21.1)은 **중심**(캔버스가 무엇을 중심으로 그려졌나)과 **선택**(옆 패널이 보이는 노드)을 따로 든다 —
 * 노드 클릭은 선택만 바꾸고, 중심은 [중심으로]·검색·지도의 [관계망에서 보기]로만 바뀐다(`graph.ts` 의 `select`·`center`).
 */
import type { AtlasMarket } from '../../data/atlas';
import { center, select, type Focus, type GraphView, type Scope } from './graph';

class AtlasSelection {
  /** 지금 보는 시장 — 지도는 이 시장 하나만 받는다(§11 페이지당 300KB). */
  market = $state<AtlasMarket>('KR');
  /** 지도에서 고른 종목 코드(없으면 null). */
  code = $state<string | null>(null);
  /** 관계망의 중심·선택. */
  graph = $state<GraphView>({ focus: null, selected: null });
  /** 관계망 시장 범위 · 상대강도 창(세션). */
  scope = $state<Scope>('both');
  window = $state<number>(20);

  /** 지도 선택 — 관계망 중심도 그 종목으로(지도의 [관계망에서 보기]). */
  pick(market: AtlasMarket, code: string | null): void {
    this.market = market;
    this.code = code;
    if (code !== null) this.graph = center(this.graph, { kind: 'instrument', market, code });
  }

  /** 관계망 노드 클릭 — 선택만(중심은 그대로). */
  selectNode(node: string | null): void {
    this.graph = select(this.graph, node);
  }

  /** [중심으로]·검색 — 중심 이동. */
  centerOn(focus: Focus): void {
    this.graph = center(this.graph, focus);
    if (focus.kind === 'instrument') {
      this.market = focus.market;
      this.code = focus.code;
    }
  }
}

export const atlasSelection = new AtlasSelection();
