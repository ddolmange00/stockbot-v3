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

/** 조건 → 화면 말. */
export const CONDITION_LABEL: Record<GemCondition, string> = { quality: '① 실적·재무', neglect: '② 소외', catalyst: '③ 촉매', chart: '④ 차트' };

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
  out.push(`종가 ${priceText(f.close, market)}${f.close_date ? ` (${f.close_date})` : ''}`);
  return out;
}

/** 축 원값과 백분위 짝(팩터 상위 행만 서버가 실어 보낸다). */
export function axisPairs(f: FactorCell): { axis: string; value: unknown; pct: unknown }[] {
  const values = f.axis_values ?? {};
  const pcts = f.axis_percentiles ?? {};
  const axes = [...new Set([...Object.keys(values), ...Object.keys(pcts)])].filter((k) => !k.endsWith('_blank_reason'));
  return axes.map((axis) => ({ axis, value: values[axis] ?? null, pct: pcts[axis] ?? null }));
}

/** 근거 원천 id → 화면 말(원문 id 는 툴팁). `dart_openapi:fnlttSinglAcntAll:CFS` → `DART 연결 재무`(정민님 10-25 E13 "코드 글자 제거"). */
export function sourceWord(src: string): string {
  const s = src.toLowerCase();
  if (s.startsWith('dart')) return s.endsWith(':cfs') ? 'DART 연결 재무' : s.endsWith(':ofs') ? 'DART 별도 재무' : 'DART 공시';
  if (s.startsWith('krx')) return 'KRX';
  if (s.startsWith('kis')) return 'KIS';
  if (s.startsWith('sec') || s.includes('edgar')) return 'SEC';
  if (s.startsWith('ksd') || s.includes('seibro')) return '예탁원';
  return src.split(/[:._]/)[0].toUpperCase();
}

/** 근거 값 — 문장 속 큰 정수 금액(원 · 달러 원값, 7자리 이상)은 억 · 조 / 달러 단위로, 주식 수 근거는 자릿수 쉼표만, 나머지 글자는 그대로. */
export function evidenceValue(value: string, part: string, market: DiscoverMarket): string {
  const shares = /주식|주수|수량|건수/.test(part);
  return value.replace(/-?\d{7,}(?:\.\d+)?/g, (m) => (shares ? countText(Number(m)) : moneyText(Number(m), market === 'US' ? 'USD' : 'KRW')));
}
