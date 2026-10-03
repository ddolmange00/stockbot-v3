/**
 * 시장구조 증거(DAT-25, 서버 `overlays.structure`)를 차트 자리로 옮기는 배치 계산(순수 함수) — 관측 전용.
 * 돌파·스윕·추세선 돌파·동일 고저·오더블록·FVG 는 서버 값이고, 여기서는 봉 번호·표식 글자·상자 구간·근거 글만 정한다.
 * 화면이 구조를 판정하거나 고르지 않는다.
 */
import type { Bar } from '../../data/instrument';
import type { EqualLevel, FairValueGap, MarketStructure, OrderBlock, StructureDirection } from '../../data/structure';
import { priceText } from './view';

/** 존 근거 목록의 구조 출처 이름 → 말. 모르는 이름은 원문 그대로. */
export const STRUCTURE_SOURCE_LABEL: Readonly<Record<string, string>> = {
  bos: 'BOS 돌파',
  choch: 'CHoCH 돌파',
  liquidity_sweep: '유동성 스윕',
  equal_highs: '동일 고점',
  equal_lows: '동일 저점',
  order_block: '오더블록',
  fair_value_gap: 'FVG',
};

/** 봉 위·아래 표식 하나 — `strong` = 스윙 깊이(크게), 아니면 내부 깊이·스윕·추세선(작게). */
export interface StructureMark {
  index: number;
  above: boolean;
  text: string;
  strong: boolean;
}

/** 상자 하나 — 봉 번호 [from, to](양끝 포함), `open` 이면 오른쪽 끝(현재)까지. */
export interface StructureBox {
  kind: 'ob' | 'fvg' | 'eq';
  from: number;
  to: number;
  open: boolean;
  lo: number;
  hi: number;
  label: string;
  dashed: boolean;
  item: OrderBlock | FairValueGap | EqualLevel;
}

export interface StructureShow {
  /** BOS/CHoCH·스윕·추세선 돌파 표식 + 동일 고저 선. */
  events?: boolean;
  orderBlocks?: boolean;
  fvg?: boolean;
}

/** 봉 이름표(일봉 "YYYY-MM-DD", 분봉 "YYYY-MM-DD HH:MM") → 봉 번호 — 서버 이름표와 같은 규칙. */
function barIndex(bars: readonly Bar[]): Map<string, number> {
  return new Map(bars.map((b, i) => [b.time ? `${b.date} ${b.time}` : b.date, i]));
}

const arrow = (d: StructureDirection) => (d === 'BULL' ? '↑' : '↓');

/** 돌파·스윕·추세선 돌파 표식 — 상승 쪽은 봉 아래, 하락 쪽은 봉 위. 보이는 봉에 없는 이름표는 뺀다. */
export function structureMarks(ms: MarketStructure | null | undefined, bars: readonly Bar[]): StructureMark[] {
  if (!ms || bars.length === 0) return [];
  const index = barIndex(bars);
  const out: StructureMark[] = [];
  const add = (at: string | null, direction: StructureDirection, text: string, strong: boolean) => {
    const i = at === null ? undefined : index.get(at);
    if (i === undefined) return;
    out.push({ index: i, above: direction === 'BEAR', text, strong });
  };
  for (const b of ms.breaks) add(b.at, b.direction, b.type === 'CHOCH' ? 'CHoCH' : 'BOS', b.depth === 'SWING');
  for (const s of ms.sweeps) add(s.at, s.direction, '스윕', false);
  for (const t of ms.trendline_breaks) add(t.at, t.direction, '추세선', false);
  return out.sort((a, b) => a.index - b.index);
}

/**
 * 오더블록·FVG·동일 고저 → 상자. 오더블록·FVG(살아 있는 것만 서버가 보냄) = 생성 봉(보이는 구간 앞이면 첫 봉)부터 현재까지,
 * 동일 고저 = 앞 피벗부터 깨진 봉(안 깨졌으면 현재)까지.
 */
export function structureBoxes(ms: MarketStructure | null | undefined, bars: readonly Bar[], show: StructureShow): StructureBox[] {
  if (!ms || bars.length === 0) return [];
  const index = barIndex(bars);
  const last = bars.length - 1;
  const out: StructureBox[] = [];
  const start = (at: string | null) => (at === null ? 0 : index.get(at));
  const push = (box: Omit<StructureBox, 'lo' | 'hi'>, lo: string, hi: string) => {
    const l = Number(lo);
    const h = Number(hi);
    if (!Number.isFinite(l) || !Number.isFinite(h)) return;
    out.push({ ...box, lo: l, hi: h });
  };
  if (show.orderBlocks) {
    for (const b of ms.order_blocks) {
      const from = start(b.created_at);
      if (from === undefined) continue;
      push({ kind: 'ob', from, to: last, open: true, label: `OB${arrow(b.direction)}`, dashed: false, item: b }, b.lo, b.hi);
    }
  }
  if (show.fvg) {
    for (const g of ms.fair_value_gaps) {
      const from = start(g.created_at);
      if (from === undefined) continue;
      const label = `${g.frame === 'W1' ? '주 FVG' : 'FVG'}${arrow(g.direction)}`;
      push({ kind: 'fvg', from, to: last, open: true, label, dashed: true, item: g }, g.lo, g.hi);
    }
  }
  if (show.events) {
    for (const e of ms.equal_levels) {
      const from = start(e.first_at);
      if (from === undefined) continue;
      const taken = e.taken_at === null ? undefined : index.get(e.taken_at);
      if (e.taken_at !== null && taken === undefined) continue;
      push({ kind: 'eq', from, to: taken ?? last, open: taken === undefined, label: e.type, dashed: true, item: e }, e.lo, e.hi);
    }
  }
  return out;
}

/** 봉 번호 `i`·가격 `price` 위의 상자 — 겹치면 폭이 좁은 것. 없으면 null. */
export function structureAt(boxes: readonly StructureBox[], i: number, price: number): StructureBox | null {
  let best: StructureBox | null = null;
  for (const b of boxes) {
    if (i < b.from || (!b.open && i > b.to)) continue;
    if (price < b.lo || price > b.hi) continue;
    if (!best || b.hi - b.lo < best.hi - best.lo) best = b;
  }
  return best;
}

const DIRECTION_WORD: Readonly<Record<StructureDirection, string>> = { BULL: '상승', BEAR: '하락' };

/** 호버 근거 줄 — 서버 값을 말로만. 글자를 자르지 않는다. */
export function structureLines(box: StructureBox): string[] {
  const before = (at: string | null, age: number | null) => at ?? (age !== null ? `${age}봉 전(보이는 구간 앞)` : '보이는 구간 앞');
  if (box.kind === 'ob') {
    const b = box.item as OrderBlock;
    return [
      `${DIRECTION_WORD[b.direction]} 오더블록 · ${priceText(b.lo)}–${priceText(b.hi)}`,
      `${b.depth === 'SWING' ? '스윙' : '내부'} ${b.cause === 'CHOCH' ? 'CHoCH' : 'BOS'} 돌파로 확정 ${b.confirmed_at ?? '보이는 구간 앞'} · 봉 ${before(b.created_at, b.age_bars)}`,
      b.mitigated_at ? `재방문 ${b.mitigated_at} · 먼 쪽 끝 종가 관통 전까지 유효` : '아직 재방문 없음',
    ];
  }
  if (box.kind === 'fvg') {
    const g = box.item as FairValueGap;
    return [
      `${DIRECTION_WORD[g.direction]} FVG${g.frame === 'W1' ? '(완료 주봉)' : ''} · ${priceText(g.lo)}–${priceText(g.hi)}`,
      `생성 ${before(g.created_at, g.age_bars)} · 확정 ${g.confirmed_at ?? '보이는 구간 앞'}`,
      g.touched_at ? `접촉 ${g.touched_at} · 아직 다 메우지 않음` : '아직 접촉 없음',
    ];
  }
  const e = box.item as EqualLevel;
  return [
    `${e.type === 'EQH' ? '동일 고점' : '동일 저점'} · ${priceText(e.lo)}${e.lo === e.hi ? '' : `–${priceText(e.hi)}`}`,
    `피벗 ${e.first_at ?? '보이는 구간 앞'} · ${e.second_at ?? '—'} · 확정 ${e.confirmed_at ?? '—'}`,
    e.taken_at ? `${e.taken_at} 넘어섬` : '아직 넘어서지 않음',
  ];
}

/** 존 호버에 덧붙일 구조 근거 한 줄 — 서버 `zone_evidence` 그대로(없으면 빈 목록). */
export function zoneEvidenceLines(ms: MarketStructure | null | undefined, zoneId: string): string[] {
  const hit = ms?.zone_evidence.find((e) => e.zone_id === zoneId);
  if (!hit || hit.sources.length === 0) return [];
  return [`구조 근거 ${hit.sources.map((s) => STRUCTURE_SOURCE_LABEL[s] ?? s).join(' · ')}(관측 전용)`];
}
