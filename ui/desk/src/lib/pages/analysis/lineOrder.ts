/**
 * 줄 기반 주문 창의 칸(정민님 10-19 확정 — 시안 OrderTicket · LineOrder 아트보드) — 순수 모형, 돈 계산 없음.
 *
 * 한 창에 '내 줄' 목록 하나: 매수 차수(최대 5) · 진입 손절(여럿) · 무효(종가, 선택 하나) · 익절(최대 3) · 지금 팔기 · 보유 익절 · 보유
 * 손절(올리기만 — 바닥 = 서버가 지키는 지금 선). 줄마다 같은 모양(이름 · 가격 + ▲▼ · 수량 · ×). 여기는 칸과 그 조작(더하기 · 지우기 ·
 * 추천 비율 · 합계 맞추기 · 줄 사이 경고)과 서버 줄과의 차이('보낼 것')만 — 본절가 · 줄마다 ₩ · R · 시드 대비 % · 호가 단위는 서버 몫
 * (T2 계약)이라 이 모듈은 셈하지 않는다. 경고는 블록 머리 한 줄의 짧은 말(정민님 10-19: "빈공간 두지말고", 설명 문장 없음).
 */

/** 한 줄 — 사람이 친 글자 그대로(가격 · 수량). */
export interface Line {
  price: string;
  qty: string;
}

/** 보유 손절 줄 — 바닥(서버가 지키는 지금 선, 올리기만) 아래로는 내리지 못한다. 새로 더한 줄은 바닥이 없다(null). */
export interface StopLine extends Line {
  floor: string | null;
}

export const MAX_LEGS = 5;
export const MAX_TPS = 3;
export const MAX_STOPS = 3;
export const RATIOS = { '1:1:1': [1, 1, 1], '1:2:2': [1, 2, 2] } as const;
export type RatioName = keyof typeof RATIOS;

/** 수량 글자 → 0 이상 정수(쉼표 · 공백 무시), 아니면 null. */
export function qtyOf(text: string): number | null {
  const t = text.replace(/[,\s]/g, '');
  if (!/^\d+$/.test(t)) return null;
  return Number(t);
}

/** 가격 글자 → 0 보다 큰 수(쉼표 무시), 아니면 null — 견주기만(셈은 서버). */
export function priceOf(text: string): number | null {
  const t = text.replace(/[,\s]/g, '');
  if (!/^\d+(\.\d+)?$/.test(t)) return null;
  const v = Number(t);
  return v > 0 ? v : null;
}

/** 줄들의 수량 합(읽지 못한 칸은 0). */
export function totalQty(lines: readonly Line[]): number {
  return lines.reduce((n, l) => n + (qtyOf(l.qty) ?? 0), 0);
}

/** `total` 주를 `ratio` 로 나눈다 — 각 몫 내림, 남는 주는 첫 줄에(시안 그대로). */
export function spread(ratio: readonly number[], total: number): number[] {
  const sum = ratio.reduce((a, c) => a + c, 0);
  if (sum <= 0 || total <= 0) return ratio.map(() => 0);
  const out = ratio.map((r) => Math.floor((total * r) / sum));
  out[0] += total - out.reduce((a, c) => a + c, 0);
  return out;
}

/**
 * 추천 비율(1:1:1 · 1:2:2) — 지금 합계를 그 비율로(합계가 줄 수보다 적으면 줄마다 1주). 줄이 모자라면 더하고(새 줄 가격 = `priceFor(i)`,
 * 모르면 앞 줄 가격), 남으면 그 비율의 줄 수까지만.
 */
export function applyRatio(legs: readonly Line[], name: RatioName, priceFor: (i: number) => string | null = () => null): Line[] {
  const ratio = RATIOS[name];
  const qs = spread(ratio, Math.max(ratio.length, totalQty(legs)));
  return ratio.map((_, i) => ({ price: legs[i]?.price ?? priceFor(i) ?? legs[legs.length - 1]?.price ?? '', qty: String(qs[i]) }));
}

/** 합계를 `total` 주로 — 줄 사이 비율은 그대로(합계 0 이면 고르게). 칩(현금 % · 위험 R)이 정한 합계를 받는다. */
export function scaleTotal(legs: readonly Line[], total: number): Line[] {
  const cur = legs.map((l) => qtyOf(l.qty) ?? 0);
  const ratio = cur.some((q) => q > 0) ? cur : legs.map(() => 1);
  const qs = spread(ratio, Math.max(legs.length, Math.floor(total)));
  return legs.map((l, i) => ({ ...l, qty: String(qs[i]) }));
}

/** 줄 더하기 — 상한이면 그대로. */
export function addLine<T extends Line>(lines: readonly T[], cap: number, make: (last: T | undefined) => T): T[] {
  return lines.length >= cap ? [...lines] : [...lines, make(lines[lines.length - 1])];
}

/** 줄 지우기 — `min` 줄은 남긴다(× 는 그때 꺼짐). */
export function removeLine<T>(lines: readonly T[], i: number, min = 0): T[] {
  return lines.length <= min ? [...lines] : lines.filter((_, j) => j !== i);
}

/** 보유 손절 줄의 가격 — 바닥 아래면 바닥으로(올리기만). */
export function raiseOnly(line: StopLine, price: string): StopLine {
  const p = priceOf(price);
  const floor = line.floor === null ? null : priceOf(line.floor);
  if (p !== null && floor !== null && p < floor) return { ...line, price: line.floor as string };
  return { ...line, price };
}

/** ▼ 가 꺼지는가 — 바닥에 닿은 보유 손절 줄. */
export function atFloor(line: StopLine): boolean {
  const p = priceOf(line.price);
  const floor = line.floor === null ? null : priceOf(line.floor);
  return p !== null && floor !== null && p <= floor;
}

const most = (lines: readonly Line[]): number | null => {
  const ps = lines.map((l) => priceOf(l.price)).filter((p): p is number => p !== null);
  return ps.length ? Math.max(...ps) : null;
};
const least = (lines: readonly Line[]): number | null => {
  const ps = lines.map((l) => priceOf(l.price)).filter((p): p is number => p !== null);
  return ps.length ? Math.min(...ps) : null;
};

/** 수량 합이 기준과 다를 때의 짧은 말 — 같으면 null. `none` = 모자람의 말, `over` = 넘침의 기준 말. */
function qtyGap(sum: number, base: number, none: string, over: string): string | null {
  if (sum < base) return `${none} ${base - sum}주`;
  if (sum > base) return `${over}보다 ${sum - base}주 많음`;
  return null;
}

/** 매수 탭 진입 손절 블록 머리 — 손절이 가장 낮은 차수 이상이면 '차수보다 낮게', 아니면 수량 차이. */
export function entryStopWarn(legs: readonly Line[], stops: readonly Line[]): string | null {
  const top = most(stops);
  const low = least(legs);
  if (top !== null && low !== null && top >= low) return '차수보다 낮게';
  if (!stops.length) return '손절 없음';
  return qtyGap(totalQty(stops), totalQty(legs), '손절 없는', '매수');
}

/** 무효(종가) 블록 머리 — 가장 낮은 차수 이상이면 '차수보다 낮게'. */
export function invalWarn(inval: string | null, legs: readonly Line[]): string | null {
  const p = inval === null ? null : priceOf(inval);
  const low = least(legs);
  return p !== null && low !== null && p >= low ? '차수보다 낮게' : null;
}

/**
 * 익절 블록 머리 — 매수 탭은 매수 합계, 매도 탭은 로트의 줄 수량(서버 `line_qty` = 보유 + 대기 차수)과 견준 수량 차이. `word` = 그 기준의
 * 이름(매수 · 보유 · 보유+차수).
 */
export function tpWarn(tps: readonly Line[], base: number, word: string): string | null {
  if (!tps.length) return null;
  return qtyGap(totalQty(tps), base, '익절선 없는', word);
}

/** 보유 손절 블록 머리 — 줄 수량과의 차이(같으면 null — 본절가는 서버 값이 있으면 화면이 그 자리에). */
export function stopWarn(stops: readonly Line[], base: number, word = '보유'): string | null {
  return qtyGap(totalQty(stops), base, '손절선 없는', word);
}

/** 같은 줄 목록인가(가격 · 수량 글자를 숫자로 견줌). */
function sameLines(a: readonly Line[], b: readonly Line[]): boolean {
  if (a.length !== b.length) return false;
  return a.every((l, i) => priceOf(l.price) === priceOf(b[i].price) && qtyOf(l.qty) === qtyOf(b[i].qty));
}

/** '보낼 것' 한 묶음 — 매도 탭에서 서버 줄과 달라진 블록. */
export type Change = { group: 'sellNow'; line: Line } | { group: 'tps'; lines: Line[] } | { group: 'stops'; lines: StopLine[] } | { group: 'inval'; price: string | null };

/** 매도 탭의 지금 칸과 서버 줄(`base`)의 차이 — 지금 팔기는 수량이 있을 때만, 나머지는 블록이 달라졌을 때 한 건씩. */
export function sellChanges(
  now: { sellNow: Line; tps: readonly Line[]; stops: readonly StopLine[]; inval: string | null },
  base: { tps: readonly Line[]; stops: readonly Line[]; inval: string | null },
): Change[] {
  const out: Change[] = [];
  if ((qtyOf(now.sellNow.qty) ?? 0) > 0) out.push({ group: 'sellNow', line: now.sellNow });
  if (!sameLines(now.tps, base.tps)) out.push({ group: 'tps', lines: [...now.tps] });
  if (!sameLines(now.stops, base.stops)) out.push({ group: 'stops', lines: [...now.stops] });
  const a = now.inval === null ? null : priceOf(now.inval);
  const b = base.inval === null ? null : priceOf(base.inval);
  if (a !== b) out.push({ group: 'inval', price: now.inval });
  return out;
}

/**
 * 보낼 묶음의 사유(리드 10-19: 서버는 사유를 감사 기록으로 요구 — 창에는 사유 칸이 없고 이 고정 문장을 싣는다). 예: "데스크 주문 창:
 * 매수 3차 · 손절 2 · 익절 1 · 무효".
 */
export function batchReason(parts: { legs?: number; buyAdd?: boolean; stops?: number; tps?: number; inval?: boolean; sellNow?: boolean }): string {
  const out: string[] = [];
  if (parts.sellNow) out.push('지금 팔기');
  if (parts.legs) out.push(`${parts.buyAdd ? '추가 매수' : '매수'}${parts.legs > 1 ? ` ${parts.legs}차` : ''}`);
  if (parts.stops) out.push(`손절 ${parts.stops}`);
  if (parts.tps) out.push(`익절 ${parts.tps}`);
  if (parts.inval) out.push('무효');
  return `데스크 주문 창: ${out.join(' · ') || '변경 없음'}`;
}

/** 지금 팔기 칩(25 · 50 · 100 %) — 팔 수 있는 주의 그 몫(내림). */
export function pctQty(sellable: number, pct: number): number {
  return Math.floor((sellable * pct) / 100);
}
