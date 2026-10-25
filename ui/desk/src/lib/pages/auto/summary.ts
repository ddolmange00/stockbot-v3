/**
 * 자동매매 시장 판 요약 줄(TERDIEN 시안 10-19 — "요약 맨 위"): 서버가 잰 거리 중 가장 가까운 손절 · 가장 가까운 E 를 고르기만 한다.
 * 거리(bp) · 가까움(near)은 서버 값(`ui.sell_slot.v1` stops[].distance_bp/near · `ui.runtime_auto.v1` waiting[].distance.entry) 그대로 —
 * 화면은 판정하지 않고, 값이 하나도 없으면 null(지어내지 않는다).
 */

const pctOf = (bp: number) => {
  const abs = Math.abs(bp);
  return `${Math.trunc(abs / 100)}.${String(abs % 100).padStart(2, '0')}%`;
};

export interface StopDistance {
  name: string;
  /** 매수 1호가에서 손절선까지(서버 bp, 양수 = 선 위). */
  distance_bp: number | null;
  near: boolean | null;
}

export function closestStop(rows: readonly StopDistance[]): { name: string; text: string; near: boolean } | null {
  const known = rows.filter((r): r is StopDistance & { distance_bp: number } => r.distance_bp !== null);
  if (!known.length) return null;
  const r = known.reduce((a, b) => (b.distance_bp < a.distance_bp ? b : a));
  return { name: r.name, text: r.distance_bp < 0 ? `손절선 아래 ${pctOf(r.distance_bp)}` : `손절까지 −${pctOf(r.distance_bp)}`, near: r.near === true };
}

export interface EntryDistance {
  name: string;
  /** 러너 기준가에서 E 까지(서버 bp, 양수 = E 가 위). */
  distance_bp: number | null;
}

export function closestEntry(rows: readonly EntryDistance[]): { name: string; text: string } | null {
  const known = rows.filter((r): r is EntryDistance & { distance_bp: number } => r.distance_bp !== null);
  if (!known.length) return null;
  const r = known.reduce((a, b) => (Math.abs(b.distance_bp) < Math.abs(a.distance_bp) ? b : a));
  return { name: r.name, text: `진입선까지 ${r.distance_bp > 0 ? '+' : r.distance_bp < 0 ? '−' : ''}${pctOf(r.distance_bp)}` };
}
