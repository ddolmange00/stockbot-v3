/**
 * 흐름 지도 — 단계 항목(model) → 캔버스 장면(engine). 순수 함수. 값은 옮겨 담기만 한다.
 * 그림에 올릴 수 없는 항목(창 값이 없는 것)은 따로 돌려준다 — 화면이 "값 없음 N" 으로 이름과 사유를 적는다(0 으로 그리지 않음).
 */
import { pctText } from '../graph';
import { mcapText } from '../view';
import type { Scene, SceneItem } from './engine';
import { coords, drawable, quadrantWords, shareText, valueAt, type FlowItem, type LevelView } from './model';

export const DRAW_LIMIT = 40;

export interface SceneBuild {
  scene: Scene;
  /** 창 값이 없어 그림에 못 올린 항목. */
  unplaced: FlowItem[];
  /** 너무 많아 그림에서 뺀 종목 수(순위 목록에는 있음). */
  hidden: number;
}

export function sceneOf(
  view: LevelView,
  axes: { long: number; short: number },
  colorWindow: number,
  mcapUnit: string,
  botCodes: ReadonlySet<string>,
): SceneBuild {
  const { shown, hidden } = drawable(view, DRAW_LIMIT);
  const items: SceneItem[] = [];
  const unplaced: FlowItem[] = [];
  for (const it of shown) {
    const { x, y } = coords(it, axes);
    if (x === null || y === null) {
      unplaced.push(it);
      continue;
    }
    const tone = valueAt(it, colorWindow)?.vs ?? null;
    items.push({
      key: it.key,
      name: it.name,
      x,
      y,
      size: it.mcap,
      tone,
      sub: pctText(tone, '%p') ?? '값 없음',
      bot: it.code !== null && botCodes.has(it.code),
      spans: it.spans.length,
      packSub: it.shareBp !== null ? (shareText(it.shareBp) ?? '') : (mcapText(it.mcap, mcapUnit) ?? ''),
    });
  }
  const w = (q: 'LEAD' | 'WEAK' | 'LAG' | 'IMPR'): [string, string] => {
    const t = quadrantWords(q, axes);
    return [t.name, t.sub];
  };
  return {
    scene: {
      key: `${view.market}|${view.parent.kind}|${view.parent.id}`,
      parentName: view.parent.name,
      items,
      quads: { lead: w('LEAD'), weak: w('WEAK'), lag: w('LAG'), impr: w('IMPR') },
      axisNames: { x: `${axes.long}세션`, y: `${axes.short}세션` },
    },
    unplaced,
    hidden,
  };
}
