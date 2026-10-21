/**
 * 흐름 지도 화면 상태 — 화면 상태일 뿐 값이 아니다(단계·선택·표시·창). 시장은 지도·관계망과 같은 `atlasSelection.market`.
 * 다른 화면(브리핑 섹터 구역·섹터 퀵)은 `flowState.open()` 으로 자리를 맡기고 `/brief/map?view=flow` 로 간다 — 지도가 받으면 한 번 쓴다.
 */
import type { AtlasMarket } from '../../../data/atlas';
import { ROOT, type FlowPath, type SortKey } from './model';

/**
 * 흐름의 표시 — 회전 산점도(§21.3 상대 추세 회전, 기본) · 일별 히트맵(DESK-1018 §3.6 C9′ 섹터 로테이션 — 섹터 · 분야 단계만) ·
 * 분기 펀드(plan/UI.md §26.4 N-PORT 섹터 흐름, 시장 단계만). 회전 · 펀드 값을 못 받으면 그림은 창 차이(60·20세션 부모 대비)로 돌아가고
 * 사유 한 줄을 적는다(빈 지도 없음).
 */
export type FlowBasis = 'rotation' | 'heatmap' | 'fund';

class FlowState {
  path = $state<FlowPath>(ROOT);
  /** 흐름 그래프에서 고른 항목 열쇠(지금 단계 안). */
  sel = $state<string | null>(null);
  /** 색·순위 값의 창(세션). */
  window = $state<number>(20);
  sort = $state<SortKey>('long');
  /** 순위 목록 — 여러 섹터에 걸친 종목만(종목 단계). */
  spansOnly = $state(false);
  basis = $state<FlowBasis>('rotation');
  /** 펀드 포지셔닝 꼬리 길이(분기): 0 · 1 · 2 · 4. */
  fundTail = $state<number>(2);
  /** 회전 보기 시점(축 위 자리, 소수 = 재생 중) — null = 마지막 세션. */
  t = $state<number | null>(null);
  /** 꼬리 길이(세션): 0 · 10(2주) · 20(4주) · 40(8주). */
  tail = $state<number>(20);
  /** 다른 화면이 맡긴 자리(한 번 쓰고 비운다). */
  request = $state<{ market: AtlasMarket | null; name: string | null; code: string | null } | null>(null);

  /** 다른 화면에서 — 시장과 섹터 이름(또는 종목 코드)으로 이 지도를 연다. */
  open(market: AtlasMarket | null, name: string | null = null, code: string | null = null): void {
    this.request = { market, name, code };
  }
}

export const flowState = new FlowState();
