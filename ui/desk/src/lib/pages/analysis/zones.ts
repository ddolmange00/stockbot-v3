/**
 * 지지·저항 존을 차트 상자로 옮기는 배치 계산(순수 함수) — 존·순위·상태·강도는 서버 값(`overlays.zones`)이고, 여기서는
 * 봉 번호(시간 구간)·진하기·이름표·근거 글만 정한다. 화면이 존을 만들거나 고르지 않는다.
 */
import type { Bar } from '../../data/instrument';
import type { SrZone, ZoneList } from '../../data/zones';
import { priceText } from './view';

export type ZoneKind = 'support' | 'resistance' | 'broken';

/** 상자 하나 — 봉 번호 [from, to](양끝 포함), `open` 이면 오른쪽 끝(현재)까지 이어 그린다. */
export interface ZoneDraw {
  zone: SrZone;
  kind: ZoneKind;
  from: number;
  to: number;
  open: boolean;
  lo: number;
  hi: number;
  /** 채움 진하기 — 서버 강도(근거 갈래 + 접촉)를 그대로 단계로. */
  alpha: number;
  label: string;
}

/** 서버 출처 이름 → 말(근거 줄). 모르는 이름은 원문 그대로. */
export const ZONE_SOURCE_LABEL: Readonly<Record<string, string>> = {
  swing_low: '스윙 저점',
  swing_high: '스윙 고점',
  weekly_support: '주봉 스윙 저점',
  weekly_resistance: '주봉 스윙 고점',
  support: '검출 베이스 저점',
  resistance: '검출 돌파선',
  prior_high: '전일 고가',
  prior_low: '전일 저가',
  ma_support: '아래 이동평균',
  ma_resistance: '위 이동평균',
  trendline_support: '아래 추세선',
  trendline_resistance: '위 추세선',
  vp_poc: '매물대 최다',
  vp_vah: '매물대 상단',
  vp_val: '매물대 하단',
  supply_zone_lo: '윗 매물 하단',
  supply_zone_hi: '윗 매물 상단',
  support_zone_lo: '지지 겹침 하단',
  support_zone_hi: '지지 겹침 상단',
  resistance_zone_lo: '저항 겹침 하단',
  resistance_zone_hi: '저항 겹침 상단',
  fib_support: '아래 피보나치',
  fib_resistance: '위 피보나치',
  pattern_target: '패턴 목표',
  orb_high: '시초 범위 고가',
  orb_low: '시초 범위 저가',
  vwap: 'VWAP',
};

const STATE_WORD: Readonly<Record<SrZone['state'], string>> = { ACTIVE: '유효', BROKEN: '이탈', FLIPPED: '역할 전환' };
const KIND_WORD: Readonly<Record<ZoneKind, string>> = { support: '지지', resistance: '저항', broken: '이탈한 존' };

/** 강도 1 → 0.06, 1 오를 때마다 0.03, 상한 0.26. 이탈한 존은 0.05(흐리게). */
export function zoneAlpha(strength: number, broken: boolean): number {
  if (broken) return 0.05;
  const s = Number.isFinite(strength) ? Math.max(1, strength) : 1;
  return Math.min(0.26, 0.06 + 0.03 * (s - 1));
}

/** 봉 이름표(일봉 "YYYY-MM-DD", 분봉 "YYYY-MM-DD HH:MM") → 봉 번호 — 서버 이름표와 같은 규칙. */
function barIndex(bars: readonly Bar[]): Map<string, number> {
  return new Map(bars.map((b, i) => [b.time ? `${b.date} ${b.time}` : b.date, i]));
}

/**
 * 서버 존 목록 → 그릴 상자. 지지·저항 = 생성 봉(보이는 구간 앞이면 첫 봉)부터 현재까지, 이탈 = 생성부터 이탈 봉까지.
 * 이탈 봉이 보이는 봉에 없으면 그리지 않는다(그릴 구간이 없다).
 */
export function zoneDraws(list: ZoneList | null | undefined, bars: readonly Bar[]): ZoneDraw[] {
  if (!list || bars.length === 0) return [];
  const index = barIndex(bars);
  const last = bars.length - 1;
  const out: ZoneDraw[] = [];
  const add = (z: SrZone, kind: ZoneKind, label: string) => {
    const from = z.created_at === null ? 0 : index.get(z.created_at);
    if (from === undefined) return;
    let to = last;
    let open = true;
    if (kind === 'broken') {
      const b = z.broken_at === null ? undefined : index.get(z.broken_at);
      if (b === undefined || b < from) return;
      to = b;
      open = false;
    }
    const lo = Number(z.lo);
    const hi = Number(z.hi);
    if (!Number.isFinite(lo) || !Number.isFinite(hi)) return;
    out.push({ zone: z, kind, from, to, open, lo, hi, alpha: zoneAlpha(z.strength, kind === 'broken'), label });
  };
  const flipped = (z: SrZone) => (z.state === 'FLIPPED' ? '·전환' : '');
  for (const z of list.supports) add(z, 'support', `지지${z.rank}${flipped(z)}`);
  for (const z of list.resistances) add(z, 'resistance', `저항${z.rank}${flipped(z)}`);
  for (const z of list.broken) add(z, 'broken', '이탈');
  return out;
}

/** 봉 번호 `i`·가격 `price` 위의 상자 — 겹치면 폭이 좁은 것(더 구체적인 존). 없으면 null. */
export function zoneAt(draws: readonly ZoneDraw[], i: number, price: number): ZoneDraw | null {
  let best: ZoneDraw | null = null;
  for (const d of draws) {
    if (i < d.from || (!d.open && i > d.to)) continue;
    if (price < d.lo || price > d.hi) continue;
    if (!best || d.hi - d.lo < best.hi - best.lo) best = d;
  }
  return best;
}

/** 호버 근거 줄 — 출처·접촉·생성·확정·마지막 반응·상태(서버 값을 말로만). 글자를 자르지 않는다. */
export function zoneLines(d: ZoneDraw): string[] {
  const z = d.zone;
  const head = d.kind === 'broken' ? KIND_WORD.broken : `${KIND_WORD[d.kind]} ${z.rank}번째`;
  const lines = [`${head} · ${priceText(z.lo)}–${priceText(z.hi)}`];
  const state = [`상태 ${STATE_WORD[z.state]}`];
  if (z.state === 'BROKEN' && z.broken_at) state.push(`${z.broken_at} 종가 이탈`);
  if (z.state === 'FLIPPED' && z.state_since) state.push(`${z.state_since}부터 ${z.role === 'SUPPORT' ? '지지' : '저항'}로 전환`);
  state.push(`접촉 ${z.touches}회`, `강도 ${z.strength}`);
  lines.push(state.join(' · '));
  lines.push(`근거 ${z.sources.map((s) => ZONE_SOURCE_LABEL[s] ?? s).join(' · ') || '—'}`);
  const created = z.created_at ?? (z.age_bars !== null ? `${z.age_bars}봉 전(보이는 구간 앞)` : '보이는 구간 앞');
  lines.push(`생성 ${created} · 확정 ${z.confirmed_at ?? '보이는 구간 앞'}(${z.confirm_lag_bars}봉 뒤)`);
  const r = z.last_reaction;
  lines.push(r ? `마지막 반응 ${r.at ?? '보이는 구간 앞'} ${r.direction === 'UP' ? '위로 벗어남' : '아래로 벗어남'}` : '마지막 반응 없음(첫 접촉 중)');
  return lines;
}

/**
 * 첫 화면 차트의 겹침 예산(2026-10-14 개편 D3 가) — 존은 서버가 지지로 둔 것 중 마지막 종가에 가장 가까운 하나, 저항으로 둔 것 중
 * 가장 가까운 하나만. 고르기만 한다: 존·역할·경계는 서버 값 그대로(화면이 존을 계산하지 않는다). 이탈한 존은 뺀다.
 * 이름표는 띠 안 왼쪽에 말로("아래 지지 246,000–249,157 · 1번 닿음") — 축 표지를 쓰지 않는다. 위·아래는 종가와 띠의 자리.
 */
export function nearestZoneDraws(draws: readonly ZoneDraw[], close: number | null): ZoneDraw[] {
  if (close === null || !Number.isFinite(close)) return [];
  const dist = (d: ZoneDraw) => (close < d.lo ? d.lo - close : close > d.hi ? close - d.hi : 0);
  let sup: ZoneDraw | null = null;
  let res: ZoneDraw | null = null;
  for (const d of draws) {
    if (d.kind === 'broken' || !d.open) continue;
    if (d.kind === 'support' && (!sup || dist(d) < dist(sup))) sup = d;
    if (d.kind === 'resistance' && (!res || dist(d) < dist(res))) res = d;
  }
  const side = (d: ZoneDraw) => (close > d.hi ? '아래' : close < d.lo ? '위' : '지금 가격이 든');
  const label = (d: ZoneDraw, role: string) => `${side(d)} ${role} ${priceText(d.zone.lo)}–${priceText(d.zone.hi)}${d.zone.touches > 0 ? ` · ${d.zone.touches}번 닿음` : ''}`;
  const out: ZoneDraw[] = [];
  if (res) out.push({ ...res, label: label(res, '저항') });
  if (sup) out.push({ ...sup, label: label(sup, '지지') });
  return out;
}
