/**
 * ui.market_context.v1 (plan/DAT.md DAT-22) — lake 의 시장 범위 feature(`MKT:KR` · `MKT:US`).
 * 시장마다: feature 별 최신값(값 · 원 시각 `ts` · 수신 시각 `available_at` · 품질 · 서버 나이 판정 `stale` · 장 마감 판정
 * `market_closed`)과 일봉 게이지 시계열(VKOSPI · KOSPI · KOSDAQ · KOSPI 공포·탐욕 일별) + 서버 표시 통계
 * (직전 대비 `change` · 창 안 백분위 `percentile`). 미장 CNN 공포·탐욕(`us_mkt_fear_greed_cnn*`)은 2026-10-18 에 수집을 뺐다(CNN
 * 약관이 자동 이용을 허락하지 않음 — 약관 부록 C5) — 서버가 남은 행을 latest·시계열에서 빼고 `latest_omitted` 로만 센다. 화면은 값을 옮기기만 한다 — 나이·마감·백분위·변화는 서버가 계산한다
 * (plan/UI.md "UI 는 표현만").
 */
import { parseState, type SectionState } from './briefing';
import { SCHEMA } from './contracts';
import { arr, fail, has, intOrNull, num, numOrNull, obj, oneOf, opt, parseEnvelope, str, strOrNull, time, timeOrNull, type Envelope, type Obj } from './guard';

export const FEATURE_KINDS = ['RATIO', 'STAT', 'PROB', 'PRICE', 'MONEY', 'QTY'] as const;
export type FeatureKind = (typeof FEATURE_KINDS)[number];
export const CONTEXT_MARKETS = ['KR', 'US'] as const;
export type ContextMarket = (typeof CONTEXT_MARKETS)[number];
/** 서버 나이 판정 규칙 — age = `stale_after_minutes` 분 · kr_session = 장중 15분 · 장 밖은 마지막 장 마감값 ·
 * kr_daily = 직전 거래일 종가까지 · kr_preopen = 그날 개장(09:00)까지 · us_weekly = 주간 발표(Fed H.10 · EIA `us_macro_*`) 12일.
 * us_weekly 가 빠져 있던 동안(10-18 ~ 10-25) 미장 거시 행 하나가 봉투 전체를 계약 오류로 떨궈 국장 공탐지수까지 '값 없음'이었다. */
export const STALE_RULES = ['age', 'kr_session', 'kr_daily', 'kr_preopen', 'us_weekly'] as const;
export type StaleRule = (typeof STALE_RULES)[number];

export interface FeatureValue {
  value_kind: FeatureKind;
  /** float kind(RATIO·STAT·PROB)의 값. */
  value: number | null;
  /** 정수 kind(PRICE·MONEY·QTY)의 값 = value_raw × 10^-value_scale. */
  value_raw: number | null;
  value_scale: number | null;
  sample_n: number | null;
  /** 값이 가리키는 순간(일봉 = 그 거래일 개장 라벨, 장중 = 수신 시각). */
  ts: string;
  available_at: string;
  quality: string;
  /** 서버 나이 판정(`stale_rule`) — 국장은 거래일 기준(장중 값 = 장 안에서 15분 · 일봉 = 직전 거래일 종가까지 · 장전 예상 = 그날
   * 개장까지), 미장 36시간. */
  stale: boolean;
  /** 장중에만 움직이는 국장 값이 지금 장이 닫혀 있어 마지막 장의 마감값으로 서 있다(서버 판정 — 지연이 아니다). */
  market_closed: boolean;
  stale_rule: StaleRule;
  /** age 규칙의 분 — 세션 규칙(kr_*)은 null. */
  stale_after_minutes: number | null;
}

export interface FeatureSeries {
  /** [시각, 값] — 오래된 것부터, 한 시각 한 점. */
  points: [string, number][];
  window_points: number;
  first_ts: string | null;
  /** 마지막 점 − 직전 점. */
  change: number | null;
  /** 마지막 값의 창 안 백분위(값 이하 비율 × 100). */
  percentile: number | null;
}

export interface MarketContextMarket {
  state: SectionState;
  partitions_read: number;
  latest: Readonly<Record<string, FeatureValue>>;
  /** `latest` 에서 뺀 지표 묶음(서버 `latest_omitted` — 화면 소비자가 없는 CFTC `cot_*` · 수집을 멈춘 Cboe `cboe_*` · CNN
   * `us_mkt_fear_greed_cnn*`) · 건수 · 사유. health 계산에 드는지는 사유가 말한다(`cot_` 는 듦, 퇴역 묶음은 안 듦). 이전 서버 = 빈 목록. */
  latest_omitted: readonly { prefix: string; count: number; reason: string }[];
  series: Readonly<Record<string, FeatureSeries>>;
}

export interface MarketContextData {
  markets: Readonly<Record<ContextMarket, MarketContextMarket>>;
  blank_reason: string | null;
}

export type MarketContextEnvelope = Envelope<typeof SCHEMA.marketContext, MarketContextData>;

function bool(value: unknown, path: string): boolean {
  if (typeof value !== 'boolean') fail(path, 'boolean', value);
  return value;
}

function parseValue(value: unknown, path: string): FeatureValue {
  const o = obj(value, path);
  return {
    value_kind: oneOf(has(o, 'value_kind', path), `${path}.value_kind`, FEATURE_KINDS),
    value: numOrNull(has(o, 'value', path), `${path}.value`),
    value_raw: intOrNull(has(o, 'value_raw', path), `${path}.value_raw`),
    value_scale: intOrNull(has(o, 'value_scale', path), `${path}.value_scale`),
    sample_n: intOrNull(has(o, 'sample_n', path), `${path}.sample_n`),
    ts: time(has(o, 'ts', path), `${path}.ts`),
    available_at: time(has(o, 'available_at', path), `${path}.available_at`),
    quality: str(has(o, 'quality', path), `${path}.quality`),
    stale: bool(has(o, 'stale', path), `${path}.stale`),
    market_closed: bool(has(o, 'market_closed', path), `${path}.market_closed`),
    stale_rule: oneOf(has(o, 'stale_rule', path), `${path}.stale_rule`, STALE_RULES),
    stale_after_minutes: numOrNull(has(o, 'stale_after_minutes', path), `${path}.stale_after_minutes`),
  };
}

function parseSeries(value: unknown, path: string): FeatureSeries {
  const o = obj(value, path);
  const points = arr(has(o, 'points', path), `${path}.points`).map((point, i): [string, number] => {
    const p = `${path}.points[${i}]`;
    const pair = arr(point, p);
    if (pair.length !== 2) fail(p, '[시각, 값]', point);
    return [time(pair[0], `${p}[0]`), num(pair[1], `${p}[1]`)];
  });
  return {
    points,
    window_points: num(has(o, 'window_points', path), `${path}.window_points`),
    first_ts: timeOrNull(has(o, 'first_ts', path), `${path}.first_ts`),
    change: numOrNull(has(o, 'change', path), `${path}.change`),
    percentile: numOrNull(has(o, 'percentile', path), `${path}.percentile`),
  };
}

function record<T>(value: unknown, path: string, parse: (v: unknown, p: string) => T): Record<string, T> {
  const o: Obj = obj(value, path);
  const out: Record<string, T> = {};
  for (const [key, item] of Object.entries(o)) out[key] = parse(item, `${path}.${key}`);
  return out;
}

function parseMarket(value: unknown, path: string): MarketContextMarket {
  const o = obj(value, path);
  return {
    state: parseState(has(o, 'state', path), `${path}.state`),
    partitions_read: num(has(o, 'partitions_read', path), `${path}.partitions_read`),
    latest: record(has(o, 'latest', path), `${path}.latest`, parseValue),
    latest_omitted:
      opt(o, 'latest_omitted') === null
        ? []
        : arr(opt(o, 'latest_omitted'), `${path}.latest_omitted`).map((x, i) => {
            const xp = `${path}.latest_omitted[${i}]`;
            const xo = obj(x, xp);
            return { prefix: str(has(xo, 'prefix', xp), `${xp}.prefix`), count: num(has(xo, 'count', xp), `${xp}.count`), reason: str(has(xo, 'reason', xp), `${xp}.reason`) };
          }),
    series: record(has(o, 'series', path), `${path}.series`, parseSeries),
  };
}

function parseData(value: unknown, path: string): MarketContextData {
  const o = obj(value, path);
  const m = obj(has(o, 'markets', path), `${path}.markets`);
  return {
    markets: {
      KR: parseMarket(has(m, 'KR', `${path}.markets`), `${path}.markets.KR`),
      US: parseMarket(has(m, 'US', `${path}.markets`), `${path}.markets.US`),
    },
    blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
  };
}

export function parseMarketContext(raw: unknown): MarketContextEnvelope {
  return parseEnvelope(raw, SCHEMA.marketContext, parseData);
}

/** 정수 kind 의 표시용 수(value_raw × 10^-scale), float kind 는 value 그대로. 값이 없으면 null. */
export function numberOf(v: FeatureValue): number | null {
  if (v.value !== null) return v.value;
  if (v.value_raw === null) return null;
  return v.value_raw / 10 ** (v.value_scale ?? 0);
}

/** 공포·탐욕 게이지·팝오버에 보일 값과 그 갈래. `prefix` = 지표 행 id 앞부분(`<prefix>_<지표>`). */
export interface FearGreedPick {
  value: FeatureValue;
  /** live = 장중 실시간, daily = 거래일 종가 산출(국장 KOSPI — 미장 게이지는 없다). */
  basis: 'live' | 'daily';
  prefix: string;
}

/**
 * 일별 행(ts = 그 거래일 개장 라벨)이 가리키는 마감 순간 — 그날 15:30 KST(stock_data `KR_SESSION_COMPLETE`). 실시간 값과 누가 더 늦은지
 * 겨룰 때 라벨(09:00)이 아니라 이 순간을 쓴다: 장중에 멈춘 실시간 값이 같은 거래일의 종가를 이기지 않게.
 */
function closeMs(daily: FeatureValue): number {
  const day = new Date(Date.parse(daily.ts) + 9 * 3_600_000).toISOString().slice(0, 10);
  return Date.parse(`${day}T15:30:00+09:00`);
}

/**
 * 국장 = 실시간(`kr_mkt_fear_greed_kospi`)과 일별 종가(`kr_mkt_fear_greed_kospi_daily`) 중 더 늦은 값 — 실시간은 그 거래일 마감
 * 순간(`closeMs`) 이후면 이기고, 장중에 멈춘 실시간은 같은 거래일 종가가 들어오면 진다. 실시간 수집이 아직 없으면 마지막 거래일
 * 종가. 값을 고르기만 하고 바꾸지 않는다. 국장만이다 — 미장 CNN 값은 2026-10-18 에 뺐고(원천 없음) 미장 줄에는 게이지가 없다.
 */
export function fearGreedOf(data: MarketContextData, market: 'KR'): FearGreedPick | null {
  const latest = data.markets[market].latest;
  const live = latest.kr_mkt_fear_greed_kospi;
  const daily = latest.kr_mkt_fear_greed_kospi_daily;
  if (live && (!daily || Date.parse(live.ts) >= closeMs(daily))) {
    return { value: live, basis: 'live', prefix: 'kr_mkt_fear_greed_kospi' };
  }
  return daily ? { value: daily, basis: 'daily', prefix: 'kr_mkt_fear_greed_kospi_daily' } : null;
}

/** 고른 값의 지표 하나. 국장 일별은 같은 거래일(같은 ts) 행만 — 그날 산출되지 않은 지표에 다른 날 값을 붙이지 않는다. */
export function fearGreedPart(data: MarketContextData, market: 'KR', pick: FearGreedPick, name: string): FeatureValue | null {
  const part = data.markets[market].latest[`${pick.prefix}_${name}`];
  if (!part) return null;
  return pick.basis === 'daily' && part.ts !== pick.value.ts ? null : part;
}

/**
 * 공탐 구성 지표 한 칸의 표시(2026-09-27 대표님 "주가 강도 · 시장 폭이 없는데 0.0 막대로 보인다" — 정직성 결함):
 * 값이 있고 품질이 HEALTHY 일 때만 막대·수(`value`), 지표 행이 없거나(그 산출에 없음) 값이 null·NaN 이거나 품질이 HEALTHY 가
 * 아니면 막대 없이 공백 표지 + 사유(`gap`). 없는 값을 0 막대로 그리지 않는다. 서버가 0 을 HEALTHY 로 보냈다면 그것은 값 0 이다
 * (화면이 0 을 결측으로 추측하지 않는다 — 결측 판정은 생산자 몫).
 */
export type ComponentCell = { kind: 'value'; value: number; stale: boolean } | { kind: 'gap'; reason: string };

export function componentCell(part: FeatureValue | null): ComponentCell {
  if (!part) return { kind: 'gap', reason: '이번 산출에 이 지표 값이 없음(생산자가 사유를 주지 않음)' };
  if (part.quality !== 'HEALTHY') return { kind: 'gap', reason: `값 없음 — 생산자 품질 ${part.quality}` };
  if (part.value === null || !Number.isFinite(part.value)) return { kind: 'gap', reason: '값 없음 — 생산자 값이 비어 있음' };
  return { kind: 'value', value: part.value, stale: part.stale };
}

/** 국장 지수 칸의 값 — 장중 실시간(`kr_mkt_<지수>_last`)과 거래일 종가(`kr_mkt_<지수>`) 중 더 늦은 것(`fearGreedOf` 와 같은 마감
 * 순간 비교) + 같은 순간의 KIS 전일 대비율(`…_change_pct`, 부호 포함 %). 대비율이 그 순간 것이 아니면 null — 다른 날 대비율을 붙이지
 * 않는다. */
export interface LakeIndexPick {
  value: FeatureValue;
  change: FeatureValue | null;
  basis: 'live' | 'daily';
}

export function lakeIndexOf(data: MarketContextData, name: 'vkospi' | 'kospi' | 'kosdaq'): LakeIndexPick | null {
  const latest = data.markets.KR.latest;
  const live = latest[`kr_mkt_${name}_last`];
  const daily = latest[`kr_mkt_${name}`];
  const pick = (value: FeatureValue, basis: 'live' | 'daily', changeId: string): LakeIndexPick => {
    const change = latest[changeId];
    return { value, basis, change: change && change.ts === value.ts ? change : null };
  };
  if (live && live.value !== null && (!daily || Date.parse(live.ts) >= closeMs(daily))) {
    return pick(live, 'live', `kr_mkt_${name}_last_change_pct`);
  }
  return daily && daily.value !== null ? pick(daily, 'daily', `kr_mkt_${name}_change_pct`) : null;
}

/** 국장 보드(KOSPI·KOSDAQ) 시장 폭 — 서버 수집 종목 수 그대로. 상승·하락이 둘 다 없으면 null. */
export interface KrBreadth {
  adv: number | null;
  unch: number | null;
  dec: number | null;
  limitUp: number | null;
  limitDown: number | null;
  /** 서버 산출 상승 ÷ (상승 + 하락). */
  ratio: FeatureValue | null;
  /** 시각·나이·마감 판정을 읽을 행(상승 종목 수). */
  head: FeatureValue;
}

export function krBreadth(data: MarketContextData, board: 'kospi' | 'kosdaq'): KrBreadth | null {
  const latest = data.markets.KR.latest;
  const count = (tail: string) => {
    const v = latest[`kr_breadth_${board}_${tail}`];
    return v ? numberOf(v) : null;
  };
  const head = latest[`kr_breadth_${board}_adv`] ?? latest[`kr_breadth_${board}_dec`];
  if (!head) return null;
  return {
    adv: count('adv'),
    unch: count('unch'),
    dec: count('dec'),
    limitUp: count('limit_up'),
    limitDown: count('limit_down'),
    ratio: latest[`kr_breadth_${board}_adv_ratio`] ?? null,
    head,
  };
}

/**
 * 미장 시장 폭 — lake `MKT:US` `us_breadth_<필드>`(`stockbot_io.derive.us_breadth` · 커널 `stock_data::breadth`: 완료 세션 하나의 거래소
 * 일봉 패널, 전 세션 종가 대비 상승 · 보합 · 하락 · 52주 신고가 · 신저가 종목 수). 서버 수 그대로이고, 머리 행(상승 수)과 같은 세션
 * (같은 `ts`)의 행만 붙인다 — 다른 세션 값을 섞지 않는다. 비율 필드(분모 · 정의가 국장 시장 폭과 다름)는 싣지 않는다. 상승 · 하락 행이
 * 둘 다 없으면 null.
 */
export interface UsBreadth {
  adv: number | null;
  unch: number | null;
  dec: number | null;
  /** 상승 · 보합 · 하락에 든 종목 수(서버 `member_count`). */
  members: number | null;
  newHigh: number | null;
  newLow: number | null;
  /** 시각 · 나이 판정을 읽을 행 — `ts` = 그 세션 정규장 개장. */
  head: FeatureValue;
}

export function usBreadth(data: MarketContextData): UsBreadth | null {
  const latest = data.markets.US.latest;
  const head = latest.us_breadth_advances ?? latest.us_breadth_declines;
  if (!head) return null;
  const count = (field: string) => {
    const v = latest[`us_breadth_${field}`];
    return v && v.ts === head.ts ? numberOf(v) : null;
  };
  return {
    adv: count('advances'),
    unch: count('unchanged'),
    dec: count('declines'),
    members: count('member_count'),
    newHigh: count('new_high_count'),
    newLow: count('new_low_count'),
    head,
  };
}

/** 장전 동시호가 예상(KOSPI·KOSDAQ) — 서버가 낡았다고 보기 전(창 끝 뒤 30분)까지만. 그 뒤에는 지난 예상이라 null. */
export interface KrPreopen {
  change: FeatureValue;
  adv: number | null;
  unch: number | null;
  dec: number | null;
}

export function krPreopen(data: MarketContextData, board: 'kospi' | 'kosdaq'): KrPreopen | null {
  const latest = data.markets.KR.latest;
  const change = latest[`kr_preopen_${board}_exp_change_pct`];
  if (!change || change.stale || change.value === null) return null;
  const count = (tail: string) => {
    const v = latest[`kr_preopen_${board}_exp_${tail}`];
    return v ? numberOf(v) : null;
  };
  return { change, adv: count('adv'), unch: count('unch'), dec: count('dec') };
}
