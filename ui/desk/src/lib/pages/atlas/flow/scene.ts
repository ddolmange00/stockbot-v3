/**
 * 흐름 지도 — 단계 항목(model) → 캔버스 장면(engine). 순수 함수. 값은 옮겨 담기만 한다.
 * 그림에 올릴 수 없는 항목(그 축 값이 없는 것)은 따로 돌려준다 — 화면이 "값 없음 N" 으로 이름과 사유를 적는다(0 으로 그리지 않음).
 * 회전 보기(§21.3)는 시점 t 의 서버 값 자리 + 지나온 `tail` 세션의 자리(꼬리)를 싣고, 범위는 공개 구간 전체 값으로 고정한다(재생 중 축이 흔들리지 않게).
 */
import { pctText } from '../graph';
import { mcapText } from '../view';
import { domainOf, type Scene, type SceneItem } from './engine';
import { axisWords, coords, drawable, quadrantAt, quadrantWords, seriesAt, shareText, valueAt, type Axes, type FlowItem, type LevelView } from './model';

export const DRAW_LIMIT = 40;

export interface SceneBuild {
  scene: Scene;
  /** 축 값이 없어 그림에 못 올린 항목. */
  unplaced: FlowItem[];
  /** 너무 많아 그림에서 뺀 종목 수(순위 목록에는 있음). */
  hidden: number;
}

/** 회전 꼬리 — t 앞 `n` 세션의 자리(오래된 순, 축 시작 전은 뺀다). */
function tailOf(it: FlowItem, t: number, n: number): ({ x: number; y: number } | null)[] {
  if (!it.rot || n <= 0) return [];
  const out: ({ x: number; y: number } | null)[] = [];
  for (let back = n; back >= 1; back--) {
    const tt = t - back;
    if (tt < 0) continue;
    const r = seriesAt(it.rot.ratio, tt);
    const m = seriesAt(it.rot.momentum, tt);
    out.push(r === null || m === null ? null : { x: r - 100, y: m - 100 });
  }
  return out;
}

/** 펀드 포지셔닝 꼬리 — t 앞 `n` 분기의 자리(오래된 순, 첫 분기 전은 뺀다). */
function fundTailOf(it: FlowItem, t: number, n: number): ({ x: number; y: number } | null)[] {
  if (!it.fund || n <= 0) return [];
  const out: ({ x: number; y: number } | null)[] = [];
  for (let back = n; back >= 1; back--) {
    const tt = t - back;
    if (tt < 0) continue;
    const x = seriesAt(it.fund.x, tt);
    const y = seriesAt(it.fund.y, tt);
    out.push(x === null || y === null ? null : { x, y });
  }
  return out;
}

/** 펀드 포지셔닝 범위 — 그림에 오른 섹터의 모든 분기 값(재생 중 축이 흔들리지 않게). */
function fundDomain(items: readonly FlowItem[]): Scene['dom'] {
  const pts: { x: number; y: number }[] = [];
  for (const it of items) {
    if (!it.fund) continue;
    it.fund.x.forEach((x, i) => {
      const y = it.fund?.y[i] ?? null;
      if (x !== null && y !== null) pts.push({ x, y });
    });
  }
  return pts.length ? domainOf(pts) : undefined;
}

/** 회전 보기 범위 — 그림에 오른 항목의 공개 구간 전체 값. */
function rotationDomain(items: readonly FlowItem[]): Scene['dom'] {
  const pts: { x: number; y: number }[] = [];
  for (const it of items) {
    if (!it.rot || it.rot.blank !== null) continue;
    it.rot.ratio.forEach((r, i) => {
      const m = it.rot?.momentum[i] ?? null;
      if (r !== null && m !== null) pts.push({ x: r - 100, y: m - 100 });
    });
  }
  return pts.length ? domainOf(pts) : undefined;
}

export function sceneOf(view: LevelView, axes: Axes, colorWindow: number, mcapUnit: string, botCodes: ReadonlySet<string>, tail = 0): SceneBuild {
  const { shown, hidden } = drawable(view, DRAW_LIMIT);
  const items: SceneItem[] = [];
  const unplaced: FlowItem[] = [];
  for (const it of shown) {
    const { x, y } = coords(it, axes);
    if (x === null || y === null) {
      unplaced.push(it);
      continue;
    }
    // 펀드 포지셔닝(§26.4): 색 = 비중 변화의 부호(사분면 색 아님), 원 넓이 = 그 분기 섹터 보유 가치.
    const fundAt = axes.fund && it.fund ? Math.round(axes.fund.t) : null;
    const tone = axes.fund ? x : (valueAt(it, colorWindow)?.vs ?? null);
    items.push({
      key: it.key,
      name: it.name,
      x,
      y,
      size: fundAt !== null && it.fund ? (it.fund.value[fundAt] ?? null) : it.mcap,
      tone,
      sub: pctText(tone, '%p') ?? '값 없음',
      bot: it.code !== null && botCodes.has(it.code),
      spans: it.spans.length,
      packSub: it.shareBp !== null ? (shareText(it.shareBp) ?? '') : (mcapText(it.mcap, mcapUnit) ?? ''),
      ...(axes.fund ? { tail: fundTailOf(it, axes.fund.t, tail) } : axes.rot ? { tail: tailOf(it, axes.rot.t, tail), quad: quadrantAt(it, axes) } : {}),
    });
  }
  const w = (q: 'LEAD' | 'WEAK' | 'LAG' | 'IMPR'): [string, string] => {
    // 사분면 이름만(TERDIEN 10-19 설명 문장 금지) — 뜻풀이는 순위·상세의 툴팁에.
    return [quadrantWords(q, axes).name, ''];
  };
  const names = axisWords(axes);
  return {
    scene: {
      key: `${view.market}|${view.parent.kind}|${view.parent.id}`,
      parentName: view.parent.name,
      items,
      quads: { lead: w('LEAD'), weak: w('WEAK'), lag: w('LAG'), impr: w('IMPR') },
      axisNames: names,
      ...(axes.fund ? { dom: fundDomain(shown) } : axes.rot ? { dom: rotationDomain(shown), axisBase: 100 } : {}),
    },
    unplaced,
    hidden,
  };
}
