/**
 * `ui.market_direction.v1` — 브리핑 시장 방향(정민님 2026-10-27 "시장방향 근거에 snp 나스닥 vix만 보여지네 … 그래서 시장방향이 뭔데
 * 알수가없다", 옵션 "그 수치가 나타내는게 뭔지 위험한지 호재인지 간단해석"). 생산자 = `stock-surface` `GET /api/v1/market-direction`
 * (물질화 모델, `/ws/v1` 주제 `market_direction` — `surface_http/market_direction.rs`, 규칙 `direction.2026-10-27.2`).
 *
 * 규칙
 * - 판정(우호 · 중립 · 경계) · 근거마다의 기울기 · 백분위 · 의미 문장 · 옵션 해석 문장은 모두 서버 값이다. 화면은 그리기만 한다
 *   (게이지 바늘 위치 = 서버 점수 ÷ 기울기를 읽은 근거 수 — 새 판정이 아니다).
 * - 판정은 근거와 함께만 그린다(정민님 "근거 지표와 함께, 단정 금지"). 판정이 없으면(근거 3개 미만) null + 사유.
 * - 값이 없으면 null + `<칸>_blank_reason`(응답 입구에서 문장으로). null 을 0 으로 바꾸지 않는다.
 * - 해석 도움말이며 측정된 매매 우위가 아니다 — 러너는 읽지 않는다.
 */
import { arr, boolOrNull, fail, has, intOrNull, list, num, numOrNull, obj, oneOf, opt, parseEnvelope, str, strOrNull, type Envelope, type Obj } from './guard';

export const MARKET_DIRECTION_SCHEMA = 'ui.market_direction.v1';

export const LEANS = ['FAVORABLE', 'NEUTRAL', 'CAUTION'] as const;
export type LeanCode = (typeof LEANS)[number];
const MARKETS = ['KR', 'US'] as const;
const UNITS = ['INDEX', 'RATIO', 'PCT', 'INDEX_CHANGE', 'PCT_POINT', 'WORD'] as const;

/** 근거 하나 — 자기 이력과 비교한 수준 + 한 줄 의미. */
export interface DirectionEvidence {
  key: string;
  label: string;
  value: number | null;
  value_blank_reason: string | null;
  unit: (typeof UNITS)[number];
  /** 이력 창 안에서 지금 값 이하인 점의 비율(0–100). 고정 규칙으로 읽는 근거(추세 · VIX 관례 구간 · 금리 폭)는 null + 사유. */
  percentile: number | null;
  percentile_blank_reason: string | null;
  window_points: number | null;
  lean: LeanCode | null;
  lean_blank_reason: string | null;
  lean_word: string | null;
  /** 타일 큰 글자의 짧은 말(높음 · 보통 · 낮음, 상승 · 횡보 · 하락 …). */
  band: string | null;
  meaning: string | null;
  meaning_blank_reason: string | null;
  /** 읽는 법(높을수록 무엇 · 몇 % 위 경계 …). */
  how: string;
  source: string;
  as_of: string | null;
  as_of_blank_reason: string | null;
  stale: boolean | null;
}

export interface DirectionMarket {
  market: (typeof MARKETS)[number];
  evidence: DirectionEvidence[];
  counts: Record<LeanCode, number>;
  verdict: LeanCode | null;
  verdict_blank_reason: string | null;
  verdict_word: string | null;
  score: number | null;
  sentence: string | null;
}

/** K200 옵션 변동성 한 줄(국장). */
export interface OptionsRead {
  vkospi_band: string | null;
  vkospi_percentile: number | null;
  put_call_oi: number | null;
  put_call_oi_rank: number | null;
  /** "최근 13거래일 중 가장 낮음" — 서버 문장의 순위 말 그대로(화면이 순위 말을 짓지 않는다). */
  put_call_oi_rank_word: string | null;
  put_call_oi_points: number;
  lean: LeanCode | null;
  lean_word: string | null;
  sentence: string | null;
  sentence_blank_reason: string | null;
  as_of: string | null;
}

/** 야간 움직임 하나 — 토큰화 perp(원주 종가 대비) 또는 K200 야간선물(기준가 대비)의 등락을 자기 1년 하루 변동과 견준 크기. */
export interface NightRead {
  /** 토큰화 perp = 국장 종목코드, 야간선물 = `K200_NIGHT_FUTURE`. */
  key: string;
  name: string;
  change_pct: number;
  price: number | null;
  move_percentile: number | null;
  move_points: number;
  /** 큰 상승 · 큰 하락 · 매우 큰 … · 평소 크기. */
  size: string | null;
  lean: LeanCode | null;
  lean_word: string | null;
  /** "1년 중 하루 변동 중 상위 6% 크기 — 큰 상승" 같은 서버 문장. 크기를 못 견주면 null + 사유. */
  read: string | null;
  read_blank_reason: string | null;
  basis: string;
}

export const NIGHT_FUTURE_KEY = 'K200_NIGHT_FUTURE';

export interface MarketDirectionData {
  rule: string;
  markets: DirectionMarket[];
  options_read: OptionsRead;
  night: NightRead[];
  rules: Record<string, string>;
}

export type MarketDirectionEnvelope = Envelope<typeof MARKET_DIRECTION_SCHEMA, MarketDirectionData>;

const why = (o: Obj, key: string, path: string): string | null => strOrNull(opt(o, `${key}_blank_reason`) ?? null, `${path}.${key}_blank_reason`);
const leanOrNull = (v: unknown, path: string): LeanCode | null => (v === null || v === undefined ? null : oneOf(v, path, LEANS));
/** 판정 점수 = 근거 기울기(+1 · 0 · −1)의 합 — 경계 쪽이면 음수(10-27 설치 실화면: 국장 −1 을 0 이상 가드가 거절해 구역 전체가 계약 불일치). */
function signedIntOrNull(value: unknown, path: string): number | null {
  const n = numOrNull(value, path);
  if (n !== null && !Number.isInteger(n)) fail(path, '정수 또는 null', value);
  return n;
}

function evidence(value: unknown, path: string): DirectionEvidence {
  const o = obj(value, path);
  return {
    key: str(has(o, 'key', path), `${path}.key`),
    label: str(has(o, 'label', path), `${path}.label`),
    value: numOrNull(has(o, 'value', path), `${path}.value`),
    value_blank_reason: why(o, 'value', path),
    unit: oneOf(has(o, 'unit', path), `${path}.unit`, UNITS),
    percentile: numOrNull(has(o, 'percentile', path), `${path}.percentile`),
    percentile_blank_reason: why(o, 'percentile', path),
    window_points: intOrNull(has(o, 'window_points', path), `${path}.window_points`),
    lean: leanOrNull(has(o, 'lean', path), `${path}.lean`),
    lean_blank_reason: why(o, 'lean', path),
    lean_word: strOrNull(has(o, 'lean_word', path), `${path}.lean_word`),
    band: strOrNull(opt(o, 'band') ?? null, `${path}.band`),
    meaning: strOrNull(has(o, 'meaning', path), `${path}.meaning`),
    meaning_blank_reason: why(o, 'meaning', path),
    how: str(has(o, 'how', path), `${path}.how`),
    source: str(has(o, 'source', path), `${path}.source`),
    as_of: strOrNull(has(o, 'as_of', path), `${path}.as_of`),
    as_of_blank_reason: why(o, 'as_of', path),
    stale: boolOrNull(has(o, 'stale', path), `${path}.stale`),
  };
}

function market(value: unknown, path: string): DirectionMarket {
  const o = obj(value, path);
  const counts = obj(has(o, 'counts', path), `${path}.counts`);
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
    evidence: list(has(o, 'evidence', path), `${path}.evidence`, evidence),
    counts: {
      FAVORABLE: num(has(counts, 'FAVORABLE', `${path}.counts`), `${path}.counts.FAVORABLE`),
      NEUTRAL: num(has(counts, 'NEUTRAL', `${path}.counts`), `${path}.counts.NEUTRAL`),
      CAUTION: num(has(counts, 'CAUTION', `${path}.counts`), `${path}.counts.CAUTION`),
    },
    verdict: leanOrNull(has(o, 'verdict', path), `${path}.verdict`),
    verdict_blank_reason: why(o, 'verdict', path),
    verdict_word: strOrNull(has(o, 'verdict_word', path), `${path}.verdict_word`),
    score: signedIntOrNull(has(o, 'score', path), `${path}.score`),
    sentence: strOrNull(has(o, 'sentence', path), `${path}.sentence`),
  };
}

function nightRead(value: unknown, path: string): NightRead {
  const o = obj(value, path);
  return {
    key: str(has(o, 'key', path), `${path}.key`),
    name: str(has(o, 'name', path), `${path}.name`),
    change_pct: num(has(o, 'change_pct', path), `${path}.change_pct`),
    price: numOrNull(has(o, 'price', path), `${path}.price`),
    move_percentile: numOrNull(has(o, 'move_percentile', path), `${path}.move_percentile`),
    move_points: num(has(o, 'move_points', path), `${path}.move_points`),
    size: strOrNull(has(o, 'size', path), `${path}.size`),
    lean: leanOrNull(has(o, 'lean', path), `${path}.lean`),
    lean_word: strOrNull(has(o, 'lean_word', path), `${path}.lean_word`),
    read: strOrNull(has(o, 'read', path), `${path}.read`),
    read_blank_reason: why(o, 'read', path),
    basis: str(has(o, 'basis', path), `${path}.basis`),
  };
}

function optionsRead(value: unknown, path: string): OptionsRead {
  const o = obj(value, path);
  return {
    vkospi_band: strOrNull(has(o, 'vkospi_band', path), `${path}.vkospi_band`),
    vkospi_percentile: numOrNull(has(o, 'vkospi_percentile', path), `${path}.vkospi_percentile`),
    put_call_oi: numOrNull(has(o, 'put_call_oi', path), `${path}.put_call_oi`),
    put_call_oi_rank: intOrNull(has(o, 'put_call_oi_rank', path), `${path}.put_call_oi_rank`),
    // 싣지 않는 이전 서버면 null(문장 `sentence` 에 같은 말이 있다).
    put_call_oi_rank_word: strOrNull(opt(o, 'put_call_oi_rank_word') ?? null, `${path}.put_call_oi_rank_word`),
    put_call_oi_points: num(has(o, 'put_call_oi_points', path), `${path}.put_call_oi_points`),
    lean: leanOrNull(has(o, 'lean', path), `${path}.lean`),
    lean_word: strOrNull(has(o, 'lean_word', path), `${path}.lean_word`),
    sentence: strOrNull(has(o, 'sentence', path), `${path}.sentence`),
    sentence_blank_reason: why(o, 'sentence', path),
    as_of: strOrNull(has(o, 'as_of', path), `${path}.as_of`),
  };
}

export function parseMarketDirection(raw: unknown): MarketDirectionEnvelope {
  return parseEnvelope(raw, MARKET_DIRECTION_SCHEMA, (value, path) => {
    const o = obj(value, path);
    const rules = obj(has(o, 'rules', path), `${path}.rules`);
    return {
      rule: str(has(o, 'rule', path), `${path}.rule`),
      markets: arr(has(o, 'markets', path), `${path}.markets`).map((m, i) => market(m, `${path}.markets[${i}]`)),
      options_read: optionsRead(has(o, 'options_read', path), `${path}.options_read`),
      night: list(has(o, 'night', path), `${path}.night`, nightRead),
      rules: Object.fromEntries(Object.entries(rules).map(([k, v]) => [k, str(v, `${path}.rules.${k}`)])),
    };
  });
}

/** 한 시장의 블록(없으면 null). */
export function directionOf(d: MarketDirectionData | null, m: 'KR' | 'US'): DirectionMarket | null {
  return d?.markets.find((x) => x.market === m) ?? null;
}

/**
 * 게이지 그리기 — 서버 점수(우호 +1 · 경계 −1 합)를 기울기를 읽은 근거 수로 나눈 위치를 반원 각도로(180° = 왼쪽 경계, 0° = 오른쪽 우호).
 * 띠 경계 = 서버 규칙의 ±2 문턱(점수 ±1.5 자리) — 근거 수가 바뀌면 띠 폭도 그만큼. 그리기 계산이지 판정이 아니다.
 */
export function gauge(m: DirectionMarket): { needle: number; leftEdge: number; rightEdge: number } | null {
  const n = m.counts.FAVORABLE + m.counts.NEUTRAL + m.counts.CAUTION;
  if (m.score === null || n === 0) return null;
  const angle = (t: number) => 90 - Math.max(-1, Math.min(1, t)) * 90;
  return { needle: angle(m.score / n), leftEdge: angle(-1.5 / n), rightEdge: angle(1.5 / n) };
}

/** 근거 값 글자(단위대로 — 단위 변환만). */
export function evidenceValue(e: DirectionEvidence): string {
  if (e.unit === 'WORD') return e.band ?? '—';
  if (e.value === null) return '—';
  const v = e.value;
  switch (e.unit) {
    case 'PCT':
      return `${v.toFixed(1)}%`;
    case 'PCT_POINT':
      return `${v > 0 ? '+' : ''}${v.toFixed(2)}%p`;
    case 'INDEX_CHANGE':
      return `${v > 0 ? '+' : ''}${v.toFixed(2)}`;
    default:
      return v.toLocaleString('ko-KR', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  }
}

/** 기울기 → 글자색 이름(우호 · 경계 · 중립). */
export function leanTone(lean: LeanCode | null): 'ok' | 'warn' | 'mid' {
  return lean === 'FAVORABLE' ? 'ok' : lean === 'CAUTION' ? 'warn' : 'mid';
}
