/**
 * 종목 발굴 표(`ui.screener.v1` `markets.<M>.discover`, FIX-1021 B5)의 순수 함수 — 그룹 거르기 · 근거 칸 · 팩터 칸 글자.
 * 값을 만들지 않는다: 그룹·등급·판정 불가 요약은 서버가 정한 것을 옮기고, 거르기는 서버 행을 빼기만 한다(서버 순서 그대로).
 */
import type { DiscoverMarket, DiscoverRow, FactorCell, GemCondition, GemPart } from '../../data/discover';
import { moneyText } from '../analysis/view';
import { countText, priceText, scoreText } from './view';

/** 그룹 코드 → 화면 말(서버 `discover::GROUPS`). */
export const GROUP_LABEL: Record<string, string> = {
  HIDDEN_GEM: '꿀종목',
  QUALITY: '실적·재무 우량',
  CATALYST: '촉매 발생',
  FACTOR_TOP: '팩터 상위',
};

/** 촉매 종류 코드 → 화면 말(서버 `catalyst_kinds`). */
export const CATALYST_LABEL: Record<string, string> = {
  BUYBACK: '자사주 취득',
  INSIDER: '내부자 순매수',
  FLOW_STREAK: '외국인·기관 연속 순매수',
  EARNINGS_SURPRISE: '실적 서프라이즈',
};

/** 조건 → 화면 말(번호 없이 — 정민님 10-26 폰 점검). */
export const CONDITION_LABEL: Record<GemCondition, string> = { quality: '실적·재무', neglect: '소외', catalyst: '촉매', chart: '차트' };

/** 생산자 플래그 → 화면 말(그 밖의 코드는 코드 그대로 — 원문). */
const FLAG_LABEL: Record<string, string> = {
  consolidated_scale_suspect: '연결이익·시총 규모 의심',
  thin_liquidity: '거래 얇음',
  stale_fiscal_vintage: '오래된 회계 기준',
  ttm_incomplete: '최근 4분기 덜 참',
  bp_equity_newer_than_anchor: '자본이 기준 시점보다 새것',
  book_to_price_unavailable: 'B/P 없음',
};

export function flagText(code: string): string {
  return FLAG_LABEL[code] ?? code;
}

/** 그룹 거르기: `all` 이면 전부, 아니면 그 그룹에 선 행만(서버 순서 그대로). */
export function rowsOf(rows: readonly DiscoverRow[], group: string): DiscoverRow[] {
  return group === 'all' ? [...rows] : rows.filter((r) => r.groups.includes(group));
}

/** 근거 한 줄: 무엇 · 값 · 원천 · 기준일 — 충족한 조건의 충족 부분만(서버가 고른 그대로). */
export interface EvidenceLine {
  condition: GemCondition;
  part: string;
  value: string;
  source: string;
  as_of: string | null;
}

const EVIDENCE_ORDER: GemCondition[] = ['quality', 'catalyst', 'neglect', 'chart'];

export function evidenceLines(row: DiscoverRow): EvidenceLine[] {
  if (row.conditions === null) return [];
  const out: EvidenceLine[] = [];
  for (const c of EVIDENCE_ORDER) {
    const cell = row.conditions[c];
    if (cell.verdict !== 'MET') continue;
    for (const p of cell.parts as GemPart[]) out.push({ condition: c, part: p.part, value: p.value, source: p.source, as_of: p.as_of });
  }
  return out;
}

/** 조건 네 칸의 판정 요약(충족 · 미충족 · 판정 불가) — 서버 판정 코드를 옮기기만. */
export function verdictWord(code: string): string {
  return code === 'MET' ? '충족' : code === 'NOT_MET' ? '미충족' : '판정 불가';
}

/** 네 조건 판정을 판정별로 묶은 한 줄 — "충족 실적·재무 · 촉매 · 미충족 소외 · 차트"(서버 판정 그대로, 순서 = 충족 · 미충족 · 판정 불가). */
export function conditionSummary(row: DiscoverRow): { word: string; labels: string[] }[] {
  if (row.conditions === null) return [];
  const conditions = row.conditions;
  const order = ['MET', 'NOT_MET', 'UNKNOWN'];
  const by = new Map<string, string[]>();
  for (const c of ['quality', 'neglect', 'catalyst', 'chart'] as GemCondition[]) {
    const v = order.includes(conditions[c].verdict) ? conditions[c].verdict : 'UNKNOWN';
    by.set(v, [...(by.get(v) ?? []), CONDITION_LABEL[c]]);
  }
  return order.filter((v) => by.has(v)).map((v) => ({ word: verdictWord(v), labels: by.get(v)! }));
}

/** 날짜 한 칸 — `2026-10-23` · `20261023` → 올해면 `10.23`, 아니면 `2025.10.23`(원문이 날짜가 아니면 그대로). */
export function dateWord(d: string | null, year: number = new Date().getFullYear()): string {
  if (!d) return '—';
  const m = /^(\d{4})-?(\d{2})-?(\d{2})$/.exec(d);
  if (!m) return d;
  return Number(m[1]) === year ? `${m[2]}.${m[3]}` : `${m[1]}.${m[2]}.${m[3]}`;
}

/** 백분위(0–100, 높을수록 좋음) → "상위 20%". */
export function topShare(pct: unknown): string | null {
  if (typeof pct !== 'number' || !Number.isFinite(pct)) return null;
  return `상위 ${Math.max(1, Math.round(100 - pct))}%`;
}

/** 팩터 칸 한 줄: 순위 · 점수 · 시총 · 중앙 거래대금 · 종가(일자) — 생산자 원값. */
export function factorLine(f: FactorCell, market: DiscoverMarket): string[] {
  const out = [`순위 ${countText(f.position)}`, `점수 ${scoreText(f.composite_score)}`];
  if (market === 'US') {
    if (f.market_cap_usd !== undefined) out.push(`시총 ${moneyText(f.market_cap_usd ?? null, 'USD')}`);
    if (f.median_dollar_volume_usd !== undefined) out.push(`거래대금 ${moneyText(f.median_dollar_volume_usd ?? null, 'USD')}`);
  } else {
    if (f.market_cap_100m !== undefined) out.push(`시총 ${f.market_cap_100m === null ? '—' : moneyText(f.market_cap_100m * 1e8, 'KRW')}`);
    if (f.median_turnover_krw !== undefined) out.push(`거래대금 ${moneyText(f.median_turnover_krw ?? null, 'KRW')}`);
  }
  out.push(`종가 ${priceText(f.close, market)}${f.close_date ? ` (${dateWord(f.close_date)})` : ''}`);
  return out;
}

/** 축 원값과 백분위 짝(팩터 상위 행만 서버가 실어 보낸다). */
export function axisPairs(f: FactorCell): { axis: string; value: unknown; pct: unknown }[] {
  const values = f.axis_values ?? {};
  const pcts = f.axis_percentiles ?? {};
  const axes = [...new Set([...Object.keys(values), ...Object.keys(pcts)])].filter((k) => !k.endsWith('_blank_reason'));
  return axes.map((axis) => ({ axis, value: values[axis] ?? null, pct: pcts[axis] ?? null }));
}

/** 근거 원천 → 화면 말(원문은 툴팁). 생산자 원천 글은 "정기보고서 재무제표(…) · 2026-06-30 기말 · 제출 … · dart_openapi:…:CFS" 처럼
 * 설명 뒤에 원천 id 가 붙는다 — id 를 찾아 `DART 연결 재무` · `SEC 재무` 로, id 가 없는 한국어 원천은 첫 토막만(정민님 10-25 E13 · 10-26). */
export function sourceWord(src: string): string {
  const s = src.toLowerCase();
  if (s.includes('dart')) return s.endsWith(':cfs') ? 'DART 연결 재무' : s.endsWith(':ofs') ? 'DART 별도 재무' : 'DART 공시';
  if (s.includes('sec_edgar') || s.includes('companyfacts') || s.startsWith('sec')) return 'SEC 재무';
  if (s.startsWith('core_screen')) return '회사순위 표';
  if (s.startsWith('krx')) return 'KRX';
  if (s.startsWith('kis')) return 'KIS';
  if (s.startsWith('ksd') || s.includes('seibro')) return '예탁원';
  if (/^[a-z0-9_:.\-]+$/.test(s)) return src.split(/[:._]/)[0].toUpperCase();
  return src.split(' · ')[0].replace(/\s*\(.*?\)/g, '').trim();
}

/** 근거 값 — 문장 속 숫자를 읽기 쉽게: 큰 정수 금액(7자리 이상, 뒤 `KRW`·`USD` 표지 포함)은 억 · 조 / 달러 단위로,
 * 주식 수 근거는 자릿수 쉼표, 1,000 이상 수는 쉼표(국장 소수는 반올림 · 미장은 둘째 자리). 날짜(2026-04-26)·작은 수는 그대로. */
export function evidenceValue(value: string, part: string, market: DiscoverMarket): string {
  const shares = /주식|주수|수량|건수/.test(part);
  const currency = market === 'US' ? 'USD' : 'KRW';
  return value.replace(/(?<![\d.\-])-?\d+(?:\.\d+)?(?![\d\-])(?: (KRW|USD)\b)?/g, (m, unit: string | undefined) => {
    const n = Number(unit ? m.slice(0, -unit.length - 1) : m);
    if (!Number.isFinite(n)) return m;
    const big = Math.abs(n) >= 1e7 && Number.isInteger(n);
    if (shares) return Math.abs(n) >= 1000 ? countText(Math.round(n)) : m;
    if (big || unit) return moneyText(n, unit ?? currency);
    if (Math.abs(n) >= 1000) return n.toLocaleString('ko-KR', { maximumFractionDigits: market === 'US' ? 2 : 0 });
    return m;
  });
}
