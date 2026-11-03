/**
 * 관계 포커스 배치(TERDIEN 시안 AtlasRelation 10-19) — 구역마다 정해진 칸에 서버 순서대로(행 먼저) 놓는다. 그림 좌표일 뿐 값이 아니다.
 * 공급사 왼쪽 · 고객 오른쪽 · 같은 분야 위 · 테마 아래 · 국장↔미장 짝 오른쪽 위 · 같은 발행사·연계 자산 가운데 바로 아래.
 *
 * 2026-11-03 정민님 "이거 글자도 좀 겹친다"(삼성전자, 1707×950): 옛 배치는 구역 칸을 무대 폭 · 높이의 비율로 잡았는데 이름표는 고정 px 라,
 * 무대 크기에 따라 '같은 테마' 머리가 마지막 공급사 줄 · 'SK스퀘어 -17.70%' 위에, 고객 '미래반도체'가 테마 '한미반도체' 위에 앉았다.
 * 이제 무대 폭(px)을 재어 받아 이름표 상자(점 + 이름 + 20세션 %)의 폭을 글자로 어림하고(위로 넉넉히 — 이름은 상한에서 말줄임),
 * 구역을 서로 겹치지 않는 칸에 쌓는다(힘 시뮬레이션 없음 — 같은 입력이면 같은 그림):
 *   위 띠    = 같은 분야(가운데) · 국장↔미장 짝(오른쪽) — 나란히 안 들어가면 위아래로
 *   가운데 띠 = 공급사 열(왼쪽 칸) | 가운데 종목 + 바로 아래 연계 | 고객 열(가운데 이름표 오른쪽 — 안 들어가면 가운데 줄 아래로)
 *   아래 띠  = 테마 — 가운데 띠의 가장 낮은 줄 아래에서 시작
 * 구역 머리는 제 줄을 따로 갖는다. 열 수는 칸 폭에 맞춰 줄이고, 1열도 안 들어가면 이름 상한을 줄인다. 내용이 무대 최소 높이보다
 * 높으면 무대를 늘린다(`height`) — 가운데 종목은 늘 무대 한가운데(지도 → 관계망 전환이 가운데 노드 자리를 잰다).
 * 좌표 = 무대 가운데(0,0) 기준 px.
 */
import { ZONE_LABEL, type FocusModel, type FocusNode, type Zone } from './focusModel';

type Side = Exclude<Zone, 'center'>;

/** 무대 가운데 기준 px 상자. */
export interface Box {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

export interface Placed {
  node: FocusNode;
  /** 점 가운데. */
  x: number;
  y: number;
  r: number;
  /** 점 + 이름표가 차지하는 상자(이름표를 그리지 않으면 점만). */
  box: Box;
}

/** 구역 머리 — (x, y) = 글자 왼쪽 위. */
export interface ZoneHeadAt {
  zone: Side;
  x: number;
  y: number;
  box: Box;
}

export interface FocusLayout {
  /** [0] = 가운데 종목(0, 0). */
  placed: Placed[];
  heads: ZoneHeadAt[];
  width: number;
  /** 무대 높이(px) — 최소 높이와 내용 높이 중 큰 값, 가운데 종목이 한가운데. */
  height: number;
  /** 이웃 이름 최대 폭(px) — 넘으면 말줄임(CSS max-width 와 같은 값). */
  nameMax: number;
  /** 가운데 이름 최대 폭(px). */
  centerNameMax: number;
}

export interface LayoutOptions {
  /** 무대 폭(px, 잰 값). */
  width: number;
  /** 무대 최소 높이(px) — 내용이 더 높으면 늘린다. */
  minHeight: number;
  /** 이웃 이름표 · 구역 머리를 그리는가(폰 = 점만, 가운데 이름만). */
  labels: boolean;
  /** 이름 옆 작은 글자(20세션 % · 다른 시장 표지) — 없으면 null. */
  aside?: (n: FocusNode) => string | null;
  /** 가운데 이름 옆 작은 글자. */
  centerAside?: string | null;
}

/** 점 반지름 — 시총 제곱근에 비례(관계 종목 안 최대 대비), 시총 없음 = 작은 고정 점. 중심은 가장 크다. */
export function radii(model: FocusModel, rMin = 5, rMax = 11): number[] {
  const all = [model.center, ...model.nodes];
  const caps = all.map((n) => (n.mcap !== null && n.mcap > 0 ? Math.sqrt(n.mcap) : null));
  const max = Math.max(1, ...caps.slice(1).filter((c): c is number => c !== null));
  return caps.map((c, i) => (i === 0 ? rMax + 6 : c === null ? rMin : rMin + ((rMax - rMin) * Math.min(1, c / max))));
}

// ── 글자 폭 어림(위로 넉넉히) — RelationFocus.svelte 의 글자 크기와 같은 값 ──

/** 이웃 이름 12.5px(500) · 옆 글자 11.5px 고정폭 · 가운데 이름 15px(700, 폰 14px) · 구역 머리 12px. */
export const FONT = { name: 12.5, aside: 11.5, center: 15, centerPhone: 14, head: 12 } as const;
/** 점 · 이름 · 옆 글자 사이(.node gap). */
const GAP = 6;
/** 이름표 한 줄 높이 상한(12.5px × 1.5). */
const LINE = 20;
/** 구역 머리 줄(글자 18 + 틈). */
const HEAD_H = 22;
const HEAD_BOX = 18;
/** 이름 상한 사다리 — 1열도 칸에 안 들어가면 다음 값으로. */
const NAME_CAPS = [132, 112, 96, 80, 64] as const;
const CENTER_CAP = 200;

/**
 * 글자 폭 어림(px) — 한글 · 한자 · 전각 1em, 라틴 대문자 0.74em(M · W 0.95), 소문자 0.6em(m · w 0.9), 숫자 0.62em, 공백 0.3em,
 * % 0.9em, 가운뎃점 0.4em, 그 밖 0.7em. 고정폭(JetBrains Mono 0.6em — 없으면 Pretendard)은 0.62em(% 0.9 · 한글 1em). 굵게 = ×1.06.
 * 실제 폭보다 작지 않게 잡는다(겹침을 막는 쪽으로 틀린다).
 */
export function textWidth(s: string, px: number, mono = false, bold = false): number {
  let em = 0;
  for (const ch of s) {
    const c = ch.codePointAt(0) ?? 0;
    if (c >= 0x1100 && c !== 0x2212) em += 1;
    else if (ch === '%') em += 0.9;
    else if (mono) em += 0.62;
    else if (c === 0xb7) em += 0.4;
    else if (ch === ' ') em += 0.3;
    else if (ch >= 'A' && ch <= 'Z') em += ch === 'M' || ch === 'W' ? 0.95 : 0.74;
    else if (ch >= 'a' && ch <= 'z') em += ch === 'm' || ch === 'w' ? 0.9 : 0.6;
    else if (ch >= '0' && ch <= '9') em += 0.62;
    else em += 0.7;
  }
  return Math.ceil(em * px * (bold ? 1.06 : 1)) + 2;
}

// ── 구역 덩어리 ──

interface Item {
  idx: number;
  r: number;
  /** 점 가운데에서 이름표 끝까지. */
  right: number;
}

interface Block {
  zone: Side;
  items: Item[];
  /** 덩어리 안 가장 큰 점 — 열 왼쪽에서 점 가운데까지. */
  rB: number;
  colW: number;
  pitch: number;
  headH: number;
  headW: number;
  cols: number;
  maxCols: number;
}

const MAX_COLS: Record<'labels' | 'dots', Record<Side, number>> = {
  labels: { supplier: 2, customer: 2, peer: 3, cross: 3, theme: 3, near: 3 },
  dots: { supplier: 3, customer: 3, peer: 6, cross: 4, theme: 6, near: 4 },
};

interface Metrics {
  pad: number;
  colGap: number;
  blockGap: number;
  bandGap: number;
}

function blockOf(zone: Side, items: Item[], labels: boolean, maxCols: number): Block {
  const rB = Math.max(...items.map((it) => it.r));
  const colW = Math.max(...items.map((it) => rB + it.right));
  const pitch = Math.max(2 * rB, labels ? LINE : 0) + 4;
  return { zone, items, rB, colW, pitch, headH: labels ? HEAD_H : 0, headW: labels ? textWidth(ZONE_LABEL[zone], FONT.head) : 0, cols: Math.min(maxCols, items.length), maxCols };
}

const rowsOf = (b: Block, cols = b.cols) => Math.ceil(b.items.length / cols);
const widthOf = (b: Block, m: Metrics, cols = b.cols) => Math.max(cols * b.colW + (cols - 1) * m.colGap, b.headW);
const heightOf = (b: Block, cols = b.cols) => b.headH + rowsOf(b, cols) * b.pitch;

/** 칸 폭 안에 드는 가장 많은 열 — 1열도 안 들면 null. */
function fitCols(b: Block, m: Metrics, room: number): number | null {
  for (let c = Math.min(b.maxCols, b.items.length); c >= 1; c -= 1) if (widthOf(b, m, c) <= room + 0.01) return c;
  return null;
}

interface Laid {
  block: Block;
  left: number;
  top: number;
}

// ── 배치 ──

/** 같은 입력이면 같은 그림 — 구역 안은 서버 순서(행 먼저). 무대 폭 · 최소 높이는 px. */
export function layoutFocus(model: FocusModel, opts: LayoutOptions = { width: 960, minHeight: 560, labels: true }): FocusLayout {
  const { labels } = opts;
  const width = Math.max(120, opts.width);
  const m: Metrics = labels ? { pad: 10, colGap: 18, blockGap: 28, bandGap: 18 } : { pad: 8, colGap: 10, blockGap: 14, bandGap: 12 };
  const rs = radii(model);
  const rC = rs[0];
  const asideW = (s: string | null | undefined) => (s ? GAP + textWidth(s, FONT.aside, true) : 0);
  const half = width / 2 - m.pad;

  // 가운데 이름표 — 무대 오른쪽 끝을 넘지 않게 상한.
  const centerFont = labels ? FONT.center : FONT.centerPhone;
  const centerAsideW = asideW(opts.centerAside);
  const centerNameMax = Math.max(24, Math.min(CENTER_CAP, Math.floor(half - rC - GAP - centerAsideW)));
  const centerRight = rC + GAP + Math.min(textWidth(model.center.name, centerFont, false, true), centerNameMax) + centerAsideW;
  const centerHalfH = Math.max(rC, LINE / 2);

  const byZone = new Map<Side, number[]>();
  model.nodes.forEach((n, i) => {
    if (n.zone === 'center') return;
    if (!byZone.has(n.zone)) byZone.set(n.zone, []);
    byZone.get(n.zone)!.push(i);
  });

  const attempt = (nameMax: number, force: boolean): Laid[] | null => {
    const items = (zone: Side): Item[] =>
      (byZone.get(zone) ?? []).map((i) => {
        const r = rs[i + 1];
        const n = model.nodes[i];
        const right = labels ? r + GAP + Math.min(textWidth(n.name, FONT.name), nameMax) + asideW(opts.aside?.(n)) : r;
        return { idx: i, r, right };
      });
    const blocks = new Map<Side, Block>();
    for (const zone of ['supplier', 'customer', 'peer', 'cross', 'theme', 'near'] as const) {
      const it = items(zone);
      if (it.length) blocks.set(zone, blockOf(zone, it, labels, MAX_COLS[labels ? 'labels' : 'dots'][zone]));
    }
    const pick = (b: Block, room: number): boolean => {
      const c = fitCols(b, m, room);
      if (c === null && !force) return false;
      b.cols = c ?? 1;
      return true;
    };
    const out: Laid[] = [];

    // 가운데 띠 — 연계(가운데 바로 아래, 가운데 점 왼쪽 끝에 맞춤).
    const near = blocks.get('near');
    let nearBottom = centerHalfH;
    let nearRight = -rC;
    if (near) {
      if (!pick(near, half + rC)) return null;
      const top = centerHalfH + 10;
      out.push({ block: near, left: -rC, top });
      nearBottom = top + heightOf(near);
      nearRight = -rC + widthOf(near, m);
    }
    const midRight = Math.max(centerRight, nearRight);

    // 공급사 — 가운데 점 왼쪽 칸, 가운데 줄에 세로 가운데.
    const sup = blocks.get('supplier');
    let midTop = -centerHalfH;
    let midBottom = nearBottom;
    if (sup) {
      const room = half - rC - m.blockGap;
      if (!pick(sup, room)) return null;
      const w = widthOf(sup, m);
      const h = heightOf(sup);
      // 칸 안 가운데(가운데 종목 쪽으로 붙이되 칸이 넓으면 띄운다).
      const right = -rC - m.blockGap - Math.max(0, (room - w) / 3);
      out.push({ block: sup, left: right - w, top: -h / 2 });
      midTop = Math.min(midTop, -h / 2);
      midBottom = Math.max(midBottom, h / 2);
    }

    // 고객 — 가운데 이름표 · 연계 오른쪽에 나란히, 안 들어가면 가운데 줄 아래로(연계 오른쪽 또는 그 아래).
    const cus = blocks.get('customer');
    if (cus) {
      const beside = half - midRight - m.blockGap;
      const c = fitCols(cus, m, beside);
      if (c !== null) {
        cus.cols = c;
        const w = widthOf(cus, m);
        const h = heightOf(cus);
        const left = midRight + m.blockGap + Math.max(0, (beside - w) / 3);
        out.push({ block: cus, left, top: -h / 2 });
        midTop = Math.min(midTop, -h / 2);
        midBottom = Math.max(midBottom, h / 2);
      } else {
        // 가운데 줄 아래 — 연계가 있으면 그 오른쪽, 자리가 없으면 연계 아래.
        const from = Math.max(rC + m.blockGap, near ? nearRight + m.blockGap : -Infinity);
        const nextTo = near ? fitCols(cus, m, half - from) : null;
        if (near && nextTo !== null) {
          cus.cols = nextTo;
          out.push({ block: cus, left: from, top: centerHalfH + 10 });
          midBottom = Math.max(midBottom, centerHalfH + 10 + heightOf(cus));
        } else {
          const left0 = rC + m.blockGap;
          if (!pick(cus, half - left0)) return null;
          const top = (near ? nearBottom : centerHalfH) + 10;
          out.push({ block: cus, left: left0, top });
          midBottom = Math.max(midBottom, top + heightOf(cus));
        }
      }
    }

    // 위 띠 — 같은 분야(가운데) · 짝(오른쪽), 아래 끝을 가운데 띠 위에 맞춘다. 나란히 안 들어가면 짝 위 · 분야 아래.
    const peer = blocks.get('peer');
    const cross = blocks.get('cross');
    const full = 2 * half;
    const topEdge = midTop - m.bandGap;
    const centred = (w: number, lo = -half, hi = half) => Math.min(Math.max(-w / 2, lo), hi - w);
    if (peer && cross) {
      let side: [number, number] | null = null;
      for (let pc = Math.min(peer.maxCols, peer.items.length); pc >= 1 && !side; pc -= 1)
        for (let cc = Math.min(cross.maxCols, cross.items.length); cc >= 1; cc -= 1)
          if (widthOf(peer, m, pc) + m.blockGap + widthOf(cross, m, cc) <= full + 0.01) {
            side = [pc, cc];
            break;
          }
      if (side) {
        [peer.cols, cross.cols] = side;
        const cw = widthOf(cross, m);
        const crossLeft = half - cw;
        out.push({ block: cross, left: crossLeft, top: topEdge - heightOf(cross) });
        out.push({ block: peer, left: centred(widthOf(peer, m), -half, crossLeft - m.blockGap), top: topEdge - heightOf(peer) });
      } else {
        if (!pick(peer, full) || !pick(cross, full)) return null;
        const peerTop = topEdge - heightOf(peer);
        out.push({ block: peer, left: centred(widthOf(peer, m)), top: peerTop });
        out.push({ block: cross, left: half - widthOf(cross, m), top: peerTop - m.bandGap - heightOf(cross) });
      }
    } else if (peer) {
      if (!pick(peer, full)) return null;
      out.push({ block: peer, left: centred(widthOf(peer, m)), top: topEdge - heightOf(peer) });
    } else if (cross) {
      if (!pick(cross, full)) return null;
      out.push({ block: cross, left: half - widthOf(cross, m), top: topEdge - heightOf(cross) });
    }

    // 아래 띠 — 테마, 가운데 띠의 가장 낮은 줄 아래에서.
    const theme = blocks.get('theme');
    if (theme) {
      if (!pick(theme, full)) return null;
      out.push({ block: theme, left: centred(widthOf(theme, m)), top: midBottom + m.bandGap });
    }
    return out;
  };

  let nameMax: number = NAME_CAPS[0];
  let laid: Laid[] | null = null;
  for (const cap of NAME_CAPS) {
    laid = attempt(cap, false);
    nameMax = cap;
    if (laid) break;
  }
  laid ??= attempt(NAME_CAPS[NAME_CAPS.length - 1], true)!;

  // 높이 — 가운데 종목이 한가운데에 오게 위 · 아래 중 먼 쪽의 두 배. 남는 높이가 있으면 위 · 아래 띠를 조금 벌린다(최대 40px).
  const extentUp = Math.max(centerHalfH, ...laid.map((l) => -l.top));
  const extentDown = Math.max(centerHalfH, ...laid.map((l) => l.top + heightOf(l.block)));
  const height = Math.ceil(Math.max(opts.minHeight, 2 * (Math.max(extentUp, extentDown) + m.pad)));
  const spare = Math.max(0, height / 2 - m.pad - Math.max(extentUp, extentDown));
  const spread = Math.min(40, spare / 2);
  const shift = (l: Laid): number => (l.block.zone === 'peer' || l.block.zone === 'cross' ? -spread : l.block.zone === 'theme' ? spread : 0);

  const placed: Placed[] = [{ node: model.center, x: 0, y: 0, r: rC, box: { x0: -rC, y0: -centerHalfH, x1: centerRight, y1: centerHalfH } }];
  const heads: ZoneHeadAt[] = [];
  for (const l of laid) {
    const b = l.block;
    const top = l.top + shift(l);
    if (labels) heads.push({ zone: b.zone, x: l.left, y: top, box: { x0: l.left, y0: top, x1: l.left + b.headW, y1: top + HEAD_BOX } });
    b.items.forEach((it, k) => {
      const c = k % b.cols;
      const row = Math.floor(k / b.cols);
      const x = l.left + c * (b.colW + m.colGap) + b.rB;
      const y = top + b.headH + row * b.pitch + b.pitch / 2;
      const hh = labels ? Math.max(it.r, LINE / 2) : it.r;
      placed.push({ node: model.nodes[it.idx], x, y, r: it.r, box: { x0: x - it.r, y0: y - hh, x1: x + it.right, y1: y + hh } });
    });
  }
  // 서버 순서(구역 순서 그대로) — 목록 · 퍼짐 순서가 배치 순서에 끌려가지 않게.
  const order = new Map(model.nodes.map((n, i) => [n.key, i]));
  placed.sort((a, b) => (a.node.zone === 'center' ? -1 : b.node.zone === 'center' ? 1 : order.get(a.node.key)! - order.get(b.node.key)!));
  return { placed, heads, width, height, nameMax, centerNameMax };
}
