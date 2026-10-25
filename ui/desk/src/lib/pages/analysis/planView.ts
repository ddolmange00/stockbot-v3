/**
 * 지금 계획(`ui.symbol_plan.v1`)을 화면에 옮기는 순수 함수 — 차트 선·상자, 사다리 표의 칸 글자.
 * 값·문장·판정은 서버 것 그대로다: 여기서는 서버 차트 좌표(`chart.lines`·`chart.zones`)를 차트 부품의 모양으로 바꾸고,
 * 이미 그린 러너 카드 레벨과 같은 가격은 한 번만 그리며, 코드를 사전 말로 옮길 뿐이다.
 */
import type { Bar, StructureZone } from '../../data/instrument';
import type { DeskPattern, PlanChartLine, PlanRow, SymbolPlanData } from '../../data/symbolPlan';
import type { Level, PlanBox } from './CandleChart.svelte';
import { priceText } from './view';

const LINE_TONE: Readonly<Record<string, Level['tone']>> = {
  TRIGGER: 'entry',
  CHASE: 'chase',
  STOP: 'stop',
  X_LINE: 'stop',
  LEG2: 'leg',
  LEG3: 'leg',
  TP1: 'target',
  TP2: 'target',
};

/** 계획 선 → 차트 레벨. 모르는 역할은 흐린 선(이름표는 서버 글자). */
export function planLevels(lines: readonly PlanChartLine[]): Level[] {
  return lines.map((l) => ({ key: l.key, price: l.price, label: l.label, tone: LINE_TONE[l.role] ?? 'chase' }));
}

/**
 * 종목 패턴 시나리오(서버 `desk_pattern`) → 차트 레벨 — 그려진 쌍마다 진입 E · 무효화 X · 하드 손절 H, 흐린 점선(`pattern`)으로
 * 러너·계획 선과 구분한다. 러너 시나리오가 있으면(`RUNNER_FIRST`) 그리지 않는다. 값은 서버 것 그대로.
 */
export function deskPatternLevels(dp: DeskPattern | null): Level[] {
  if (!dp || dp.status !== 'SCENARIOS') return [];
  const out: Level[] = [];
  for (const s of dp.scenarios) {
    if (s.status !== 'SCENARIO') continue;
    const name = `패턴 ${s.setup.split('_')[0]}`;
    if (s.entry !== null) out.push({ key: `pattern-${s.setup}-${s.timing}-e`, price: s.entry, label: `${name} 진입`, tone: 'pattern' });
    if (s.invalidation !== null) out.push({ key: `pattern-${s.setup}-${s.timing}-x`, price: s.invalidation, label: `${name} 무효`, tone: 'pattern' });
    if (s.hard_stop !== null) out.push({ key: `pattern-${s.setup}-${s.timing}-h`, price: s.hard_stop, label: `${name} 손절`, tone: 'pattern' });
  }
  return out;
}

/** 러너 카드 레벨 뒤에 계획 선을 붙인다 — 같은 가격(10진 문자열이 같은 값)의 선은 한 번만. */
export function mergeLevels(first: readonly Level[], plan: readonly Level[]): Level[] {
  const seen = new Set(first.map((l) => Number(l.price)));
  return [...first, ...plan.filter((l) => !seen.has(Number(l.price)))];
}

/** 손절 쪽 색으로 그리는 계획 상자 역할 — 손절 근거 존, §4-1 쿠션(H~X). 나머지(기다리는 자리·정상 눌림 대역)는 자리 색. */
const STOP_BOX_ROLES: ReadonlySet<string> = new Set(['STOP_ZONE', 'HARD_STOP_CUSHION']);

/**
 * 계획 존 → 차트 상자. 시작 = 존이 생긴 거래일(그 날 봉이 없으면 그 뒤 첫 봉, 보이는 구간 앞이면 첫 봉), 끝 = 현재까지.
 * §4-1 대역(정상 눌림 X~트리거 · 쿠션 H~X)도 서버가 준 lo·hi 그대로 — 여기서 X·H 를 계산하지 않는다.
 */
export function planBoxes(plan: SymbolPlanData | null, bars: readonly Bar[]): PlanBox[] {
  if (!plan || bars.length === 0) return [];
  const out: PlanBox[] = [];
  for (const z of plan.chart.zones) {
    const lo = Number(z.lo);
    const hi = Number(z.hi);
    if (!Number.isFinite(lo) || !Number.isFinite(hi)) continue;
    const at = z.from === null ? 0 : bars.findIndex((b) => b.date >= (z.from as string));
    out.push({ key: z.key, lo, hi, from: at < 0 ? bars.length - 1 : at, label: z.label, tone: STOP_BOX_ROLES.has(z.role) ? 'stop' : 'wait' });
  }
  return out;
}

/**
 * 러너 지지 존 상자(서버 `structure_zone`, 세대 17) — 준비됐고 존이 있을 때만, 기준 봉의 세션부터 끝까지.
 * 계획 상자(데스크 존 계산)보다 먼저 그린다.
 */
export function runnerZoneBox(zone: StructureZone | null, bars: readonly Bar[]): PlanBox[] {
  if (!zone || zone.status !== 'READY' || !zone.has_zone || bars.length === 0) return [];
  const lo = Number(zone.lo);
  const hi = Number(zone.hi);
  if (zone.lo === null || zone.hi === null || !Number.isFinite(lo) || !Number.isFinite(hi)) return [];
  const at = zone.as_of_date === null ? 0 : bars.findIndex((b) => b.date >= (zone.as_of_date as string));
  return [{ key: 'runner-zone', lo, hi, from: at < 0 ? bars.length - 1 : at, label: '러너 지지 존', tone: 'runner' }];
}

/** 사다리 칸의 가격 글자 — 구간이면 "lo ~ hi", 하나면 그 값, 없으면 "—". */
export function rowPrice(r: PlanRow): string {
  if (r.price !== null && r.price_to !== null) return `${priceText(r.price)} ~ ${priceText(r.price_to)}`;
  return r.price !== null ? priceText(r.price) : '—';
}

/** 화면에 그릴 사다리 — 활성 판본의 칸, 그 판본이 사다리를 안 쓰면 "활성 시" 칸도 함께. */
export function ladderColumns(plan: SymbolPlanData): { title: string; rows: PlanRow[]; note: string | null }[] {
  const l = plan.ladder;
  if (!l) return [];
  const out = [{ title: `지금 판본 ${l.version ?? '—'}`, rows: l.rows, note: l.refusal?.text ?? null }];
  // '활성 시' 열은 판본이 아니라 사다리 정책으로 부른다 — 서버의 사람 말(`policy_name`), 정책 id 는 글자로 쓰지 않음.
  if (!l.active && l.if_active) out.push({ title: `${l.if_active.policy_name ?? '사다리 정책'} 활성 시`, rows: l.if_active.rows, note: l.if_active.refusal?.text ?? null });
  return out;
}

/** 조건부 빈도 한 칸 — 비율(구간) · 표본, 비율이 없으면 사유 대신 표본만. 서버 숫자를 % 로만 바꾼다. */
export function estimateText(e: { n: number | null; n_eff: number | null; rate: number | null; ci_lo: number | null; ci_hi: number | null } | null): string {
  if (!e) return '—';
  const pct = (v: number) => `${Math.round(v * 100)}%`;
  const sample = `표본 ${e.n ?? '—'}건 · 유효 ${e.n_eff === null ? '—' : e.n_eff.toFixed(1)}`;
  if (e.rate === null || e.ci_lo === null || e.ci_hi === null) return `비율 없음 · ${sample}`;
  return `${pct(e.rate)} (${pct(e.ci_lo)}~${pct(e.ci_hi)}) · ${sample}`;
}
