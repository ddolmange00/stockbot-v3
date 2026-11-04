/**
 * `ui.portfolio_risk.v1` — DESK-1018 §3.3 C3: 시장 기본(모의) 계좌 보유를 한 장부로 — 섹터 노출 · 포트 베타와 베타 조정 노출 · 보유끼리의 상관 ·
 * 오늘 손익(체결 단위, 증권사 일간 손익 정의). 생산자 = `stock-surface` `GET /api/v1/runtime/portfolio-risk?market=KR|US[&account=]`
 * (요청 때 판독 — `surface_http/runtime/portfolio_risk.rs`).
 *
 * 규칙
 * - 계산·판정은 서버 몫이다. 화면은 숫자와 그 규칙 문장(`rules`)을 그대로 보인다 — 위험 등급 · 점수를 만들지 않는다.
 * - 값이 없으면 null + `<칸>_blank_reason`(SB-52 — 응답 입구에서 문장으로 바뀐다). 가드는 null 을 0 으로 바꾸지 않는다.
 * - 오늘 손익 합계는 모든 종목이 값을 낼 때만 온다(일부 합은 합계가 아니다 — 서버 규칙).
 * - 강약(오늘 % · 지수 대비 %p · 섹터 대비 %p)도 서버 값이다 — 화면은 빼기를 다시 하지 않는다. 지수·섹터 값은 지도 장중 스윕의 KIS
 *   대비율이고, 그 세션의 것이 아니거나 낡았으면 null + 사유(`rules.strength`). 기여 ₩ = 그 종목의 `day.gross` 그대로.
 */
import { date, dateOrNull, type Envelope, fail, has, intOrNull, list, num, numOrNull, obj, type Obj, oneOf, opt, parseEnvelope, signedIntOrNull, str, strOrNull, timeOrNull } from './guard';

export const PORTFOLIO_RISK_SCHEMA = 'ui.portfolio_risk.v1';

const MARKETS = ['KR', 'US'] as const;
const SOURCE_KINDS = ['KIS_INDEX', 'SECTOR_ETF', 'ETF'] as const;
const SWEEP_STATUSES = ['LIVE', 'STALE', 'CLOSED', 'NOT_READY'] as const;

/**
 * 스윕 값의 원천 — `KIS_INDEX` = KIS 업종지수(국장 섹터 · 국장 기준 지수, `id` = 업종 코드), `SECTOR_ETF` = 선언 매핑이 섹터와 짝지은
 * SPDR 섹터 ETF(`id` = 펀드, `name` = 선언 섹터 이름), `ETF` = 미장 기준 종목(`id` = 티커).
 */
export interface RiskSource {
  kind: (typeof SOURCE_KINDS)[number];
  id: string;
  name: string | null;
}

/** 한 종목의 오늘 손익(수수료 전 gross, 오늘 체결의 배분 수수료는 따로). */
export interface RiskDay {
  gross: number;
  realized: number;
  unrealized: number;
  fees: number;
  net: number;
  /** 기준 세션 종가 시점 보유 수량. */
  prev_qty: number;
  bought: number;
  sold: number;
  session: string;
  base_session: string;
  /** 기준 세션 종가 — 기준 세션 보유가 없으면 null(필요 없음). */
  base_close: number | null;
}

/** 보유 종목 한 줄. */
export interface RiskHolding {
  held: true;
  instrument_id: string;
  symbol: string | null;
  symbol_blank_reason: string | null;
  name: string | null;
  qty: number;
  sector_id: string;
  sector_name: string;
  market_value: number;
  weight_bp: number | null;
  weight_bp_blank_reason: string | null;
  beta: number | null;
  beta_blank_reason: string | null;
  beta_sample: number | null;
  corr_index: number | null;
  corr_index_blank_reason: string | null;
  day: RiskDay | null;
  day_blank_reason: string | null;
  /** 러너 기준가(오늘 손익이 쓰는 같은 값). */
  mark_price: number | null;
  mark_as_of: string | null;
  /** 기준 세션 완료 일봉 종가(오늘 % 의 분모). */
  base_close: number | null;
  base_close_blank_reason: string | null;
  /** 오늘 %(기준가 ÷ 기준 종가 − 1). */
  today_pct: number | null;
  today_pct_blank_reason: string | null;
  /** 오늘 % − 기준 종목 오늘 %, %p. */
  vs_index_pp: number | null;
  vs_index_pp_blank_reason: string | null;
  sector_source: RiskSource | null;
  sector_today_pct: number | null;
  sector_today_pct_blank_reason: string | null;
  sector_at: string | null;
  /** 오늘 % − 섹터 오늘 %, %p. */
  vs_sector_pp: number | null;
  vs_sector_pp_blank_reason: string | null;
  /** 직전 세션 강약(O-26) — 오늘 값이 비었고 스윕의 마지막 값이 직전 세션 것일 때만(장 전 · 일봉 도착 전). 날짜를 붙여 보인다 — 오늘 값이 아님. */
  prev_session: RiskPrevSession | null;
}

/** 직전 세션 강약 — 지도 장중 스윕의 그 세션 마지막 값(KIS 전일 대비율), 종목 · 기준 종목 · 섹터 같은 스윕. 값은 서버 그대로. */
export interface RiskPrevSession {
  session: string;
  today_pct: number;
  at: string | null;
  index_today_pct: number | null;
  vs_index_pp: number | null;
  vs_index_pp_blank_reason: string | null;
  sector_today_pct: number | null;
  vs_sector_pp: number | null;
  vs_sector_pp_blank_reason: string | null;
  basis: string;
}

/** 오늘 다 판 종목 — 실현 몫만. */
export interface RiskSoldOut {
  held: false;
  instrument_id: string;
  symbol: string | null;
  day: RiskDay | null;
  day_blank_reason: string | null;
}

export interface RiskSector {
  id: string;
  name: string;
  market_value: number;
  weight_bp: number | null;
  holdings: number;
}

export interface PortfolioRiskData {
  market: 'KR' | 'US';
  account_id: string | null;
  account_blank_reason: string | null;
  summary: {
    holdings: number;
    market_value_total: number;
    nav: number | null;
    nav_blank_reason: string | null;
    portfolio_beta: number | null;
    portfolio_beta_blank_reason: string | null;
    beta_coverage_bp: number | null;
    beta_adjusted_exposure_bp_of_nav: number | null;
    beta_adjusted_exposure_bp_of_nav_blank_reason: string | null;
    day_gross: number | null;
    day_fees: number | null;
    day_net: number | null;
    day_gross_blank_reason: string | null;
    day_sessions: { session: string; base_session: string } | null;
    day_sessions_blank_reason: string | null;
    mean_pairwise_corr: number | null;
    mean_pairwise_corr_blank_reason: string | null;
    largest_sector: { id: string; name: string; weight_bp: number | null } | null;
  };
  sectors: RiskSector[];
  holdings: (RiskHolding | RiskSoldOut)[];
  excluded: { instrument_id: string; symbol: string | null; reason: string }[];
  correlation: {
    codes: string[];
    /** 정사각 — 대각 1, 겹침 부족 = null. */
    matrix: (number | null)[][];
    window: number;
    min: number;
    max_holdings: number;
    pairs_insufficient: number;
  };
  benchmark: { instrument_id: string | null; sessions: number | null };
  /** 강약 표의 공통 값 — 스윕 상태와 기준 종목의 오늘 %. */
  strength: {
    session: string | null;
    session_blank_reason: string | null;
    session_state: string | null;
    sweep_status: (typeof SWEEP_STATUSES)[number];
    /** LIVE 가 아닐 때 그 까닭(서버 문장). */
    sweep_status_reason: string | null;
    sweep_as_of: string | null;
    sweep_as_of_blank_reason: string | null;
    benchmark_source: RiskSource | null;
    benchmark_today_pct: number | null;
    benchmark_today_pct_blank_reason: string | null;
    benchmark_at: string | null;
  };
  rules: { sector: string; beta: string; correlation: string; day: string; strength: string };
  /** 원장으로 다시 세우지 못한 종목 등(서버 결함 행). */
  row_defects: { table: string; key: string; reason: string }[];
}

export type PortfolioRiskEnvelope = Envelope<typeof PORTFOLIO_RISK_SCHEMA, PortfolioRiskData>;

/** `<key>_blank_reason` — 서버가 null 칸 옆에 싣는다(없는 키 = 사유 없음). */
function why(o: Obj, key: string, path: string): string | null {
  return strOrNull(opt(o, `${key}_blank_reason`) ?? null, `${path}.${key}_blank_reason`);
}

function day(value: unknown, path: string): RiskDay | null {
  if (value === null) return null;
  const o = obj(value, path);
  const basis = obj(has(o, 'basis', path), `${path}.basis`);
  const bp = `${path}.basis`;
  return {
    gross: num(has(o, 'gross', path), `${path}.gross`),
    realized: num(has(o, 'realized', path), `${path}.realized`),
    unrealized: num(has(o, 'unrealized', path), `${path}.unrealized`),
    fees: num(has(o, 'fees', path), `${path}.fees`),
    net: num(has(o, 'net', path), `${path}.net`),
    prev_qty: num(has(o, 'prev_qty', path), `${path}.prev_qty`),
    bought: num(has(o, 'bought', path), `${path}.bought`),
    sold: num(has(o, 'sold', path), `${path}.sold`),
    session: date(has(basis, 'session', bp), `${bp}.session`),
    base_session: date(has(basis, 'base_session', bp), `${bp}.base_session`),
    base_close: numOrNull(has(basis, 'base_close', bp), `${bp}.base_close`),
  };
}

/** 서버 원천 객체 → `{kind, id, name}`(종류마다 이름이 다른 키를 한 모양으로 — 값은 그대로). */
function source(value: unknown, path: string): RiskSource | null {
  if (value === null) return null;
  const o = obj(value, path);
  const kind = oneOf(has(o, 'kind', path), `${path}.kind`, SOURCE_KINDS);
  const idKey = kind === 'KIS_INDEX' ? 'code' : kind === 'SECTOR_ETF' ? 'fund' : 'symbol';
  const nameKey = kind === 'SECTOR_ETF' ? 'sector_name' : 'name';
  return {
    kind,
    id: str(has(o, idKey, path), `${path}.${idKey}`),
    name: strOrNull(opt(o, nameKey) ?? null, `${path}.${nameKey}`),
  };
}

function holding(value: unknown, path: string): RiskHolding | RiskSoldOut {
  const o = obj(value, path);
  const held = has(o, 'held', path);
  const instrument_id = str(has(o, 'instrument_id', path), `${path}.instrument_id`);
  const symbol = strOrNull(has(o, 'symbol', path), `${path}.symbol`);
  const d = day(has(o, 'day', path), `${path}.day`);
  if (held === false) return { held: false, instrument_id, symbol, day: d, day_blank_reason: why(o, 'day', path) };
  if (held !== true) fail(`${path}.held`, 'true 또는 false', held);
  return {
    held: true,
    instrument_id,
    symbol,
    symbol_blank_reason: why(o, 'symbol', path),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    qty: num(has(o, 'qty', path), `${path}.qty`),
    sector_id: str(has(o, 'sector_id', path), `${path}.sector_id`),
    sector_name: str(has(o, 'sector_name', path), `${path}.sector_name`),
    market_value: num(has(o, 'market_value', path), `${path}.market_value`),
    weight_bp: intOrNull(has(o, 'weight_bp', path), `${path}.weight_bp`),
    weight_bp_blank_reason: why(o, 'weight_bp', path),
    beta: numOrNull(has(o, 'beta', path), `${path}.beta`),
    beta_blank_reason: why(o, 'beta', path),
    beta_sample: intOrNull(has(o, 'beta_sample', path), `${path}.beta_sample`),
    corr_index: numOrNull(has(o, 'corr_index', path), `${path}.corr_index`),
    corr_index_blank_reason: why(o, 'corr_index', path),
    day: d,
    day_blank_reason: why(o, 'day', path),
    ...markOf(opt(o, 'mark') ?? null, `${path}.mark`),
    base_close: numOrNull(has(o, 'base_close', path), `${path}.base_close`),
    base_close_blank_reason: why(o, 'base_close', path),
    today_pct: numOrNull(has(o, 'today_pct', path), `${path}.today_pct`),
    today_pct_blank_reason: why(o, 'today_pct', path),
    vs_index_pp: numOrNull(has(o, 'vs_index_pp', path), `${path}.vs_index_pp`),
    vs_index_pp_blank_reason: why(o, 'vs_index_pp', path),
    sector_source: source(has(o, 'sector_source', path), `${path}.sector_source`),
    sector_today_pct: numOrNull(has(o, 'sector_today_pct', path), `${path}.sector_today_pct`),
    sector_today_pct_blank_reason: why(o, 'sector_today_pct', path),
    sector_at: timeOrNull(has(o, 'sector_at', path), `${path}.sector_at`),
    vs_sector_pp: numOrNull(has(o, 'vs_sector_pp', path), `${path}.vs_sector_pp`),
    vs_sector_pp_blank_reason: why(o, 'vs_sector_pp', path),
    prev_session: prevSession(opt(o, 'prev_session') ?? null, `${path}.prev_session`),
  };
}

function prevSession(value: unknown, path: string): RiskPrevSession | null {
  if (value === null) return null;
  const o = obj(value, path);
  return {
    session: date(has(o, 'session', path), `${path}.session`),
    today_pct: num(has(o, 'today_pct', path), `${path}.today_pct`),
    at: timeOrNull(has(o, 'at', path), `${path}.at`),
    index_today_pct: numOrNull(has(o, 'index_today_pct', path), `${path}.index_today_pct`),
    vs_index_pp: numOrNull(has(o, 'vs_index_pp', path), `${path}.vs_index_pp`),
    vs_index_pp_blank_reason: why(o, 'vs_index_pp', path),
    sector_today_pct: numOrNull(has(o, 'sector_today_pct', path), `${path}.sector_today_pct`),
    vs_sector_pp: numOrNull(has(o, 'vs_sector_pp', path), `${path}.vs_sector_pp`),
    vs_sector_pp_blank_reason: why(o, 'vs_sector_pp', path),
    basis: str(has(o, 'basis', path), `${path}.basis`),
  };
}

/** 러너 기준가 블록(`valuation.mark`)에서 툴팁이 쓰는 두 값 — 가격은 서버 문자열 소수. */
function markOf(value: unknown, path: string): { mark_price: number | null; mark_as_of: string | null } {
  if (value === null) return { mark_price: null, mark_as_of: null };
  const m = obj(value, path);
  const price = opt(m, 'price') ?? null;
  return {
    mark_price: price === null ? null : num(typeof price === 'string' ? Number(price) : price, `${path}.price`),
    mark_as_of: timeOrNull(opt(m, 'as_of') ?? null, `${path}.as_of`),
  };
}

function strength(value: unknown, path: string): PortfolioRiskData['strength'] {
  const o = obj(value, path);
  return {
    session: dateOrNull(has(o, 'session', path), `${path}.session`),
    session_blank_reason: why(o, 'session', path),
    session_state: strOrNull(has(o, 'session_state', path), `${path}.session_state`),
    sweep_status: oneOf(has(o, 'sweep_status', path), `${path}.sweep_status`, SWEEP_STATUSES),
    sweep_status_reason: strOrNull(opt(o, 'sweep_status_reason') ?? null, `${path}.sweep_status_reason`),
    sweep_as_of: timeOrNull(has(o, 'sweep_as_of', path), `${path}.sweep_as_of`),
    sweep_as_of_blank_reason: why(o, 'sweep_as_of', path),
    benchmark_source: source(has(o, 'benchmark_source', path), `${path}.benchmark_source`),
    benchmark_today_pct: numOrNull(has(o, 'benchmark_today_pct', path), `${path}.benchmark_today_pct`),
    benchmark_today_pct_blank_reason: why(o, 'benchmark_today_pct', path),
    benchmark_at: timeOrNull(has(o, 'benchmark_at', path), `${path}.benchmark_at`),
  };
}

function summary(value: unknown, path: string): PortfolioRiskData['summary'] {
  const o = obj(value, path);
  const sessions = has(o, 'day_sessions', path);
  const sp = `${path}.day_sessions`;
  const largest = has(o, 'largest_sector', path);
  const lp = `${path}.largest_sector`;
  return {
    holdings: num(has(o, 'holdings', path), `${path}.holdings`),
    market_value_total: num(has(o, 'market_value_total', path), `${path}.market_value_total`),
    nav: numOrNull(has(o, 'nav', path), `${path}.nav`),
    nav_blank_reason: why(o, 'nav', path),
    portfolio_beta: numOrNull(has(o, 'portfolio_beta', path), `${path}.portfolio_beta`),
    portfolio_beta_blank_reason: why(o, 'portfolio_beta', path),
    beta_coverage_bp: intOrNull(has(o, 'beta_coverage_bp', path), `${path}.beta_coverage_bp`),
    beta_adjusted_exposure_bp_of_nav: signedIntOrNull(has(o, 'beta_adjusted_exposure_bp_of_nav', path), `${path}.beta_adjusted_exposure_bp_of_nav`),
    beta_adjusted_exposure_bp_of_nav_blank_reason: why(o, 'beta_adjusted_exposure_bp_of_nav', path),
    day_gross: numOrNull(has(o, 'day_gross', path), `${path}.day_gross`),
    day_fees: numOrNull(has(o, 'day_fees', path), `${path}.day_fees`),
    day_net: numOrNull(has(o, 'day_net', path), `${path}.day_net`),
    day_gross_blank_reason: why(o, 'day_gross', path),
    day_sessions:
      sessions === null
        ? null
        : (() => {
            const s = obj(sessions, sp);
            return { session: date(has(s, 'session', sp), `${sp}.session`), base_session: date(has(s, 'base_session', sp), `${sp}.base_session`) };
          })(),
    day_sessions_blank_reason: why(o, 'day_sessions', path),
    mean_pairwise_corr: numOrNull(has(o, 'mean_pairwise_corr', path), `${path}.mean_pairwise_corr`),
    mean_pairwise_corr_blank_reason: why(o, 'mean_pairwise_corr', path),
    largest_sector:
      largest === null
        ? null
        : (() => {
            const l = obj(largest, lp);
            return { id: str(has(l, 'id', lp), `${lp}.id`), name: str(has(l, 'name', lp), `${lp}.name`), weight_bp: intOrNull(has(l, 'weight_bp', lp), `${lp}.weight_bp`) };
          })(),
  };
}

function correlation(value: unknown, path: string): PortfolioRiskData['correlation'] {
  const o = obj(value, path);
  const codes = list(has(o, 'codes', path), `${path}.codes`, (v, p) => str(v, p));
  const matrix = list(has(o, 'matrix', path), `${path}.matrix`, (row, p) => list(row, p, (v, q) => numOrNull(v, q)));
  // 정사각이 아니면 격자를 그릴 수 없다 — 계약 불일치.
  if (matrix.length !== codes.length || matrix.some((r) => r.length !== codes.length)) {
    fail(`${path}.matrix`, `${codes.length}×${codes.length} 정사각`, matrix);
  }
  return {
    codes,
    matrix,
    window: num(has(o, 'window', path), `${path}.window`),
    min: num(has(o, 'min', path), `${path}.min`),
    max_holdings: num(has(o, 'max_holdings', path), `${path}.max_holdings`),
    pairs_insufficient: num(has(o, 'pairs_insufficient', path), `${path}.pairs_insufficient`),
  };
}

export function parsePortfolioRisk(raw: unknown): PortfolioRiskEnvelope {
  return parseEnvelope(raw, PORTFOLIO_RISK_SCHEMA, (value, path) => {
    const o = obj(value, path);
    const account = has(o, 'account', path);
    const bench = obj(has(o, 'benchmark', path), `${path}.benchmark`);
    const rules = obj(has(o, 'rules', path), `${path}.rules`);
    const rp = `${path}.rules`;
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
      account_id: account === null ? null : str(has(obj(account, `${path}.account`), 'account_id', `${path}.account`), `${path}.account.account_id`),
      account_blank_reason: why(o, 'account', path),
      summary: summary(has(o, 'summary', path), `${path}.summary`),
      sectors: list(has(o, 'sectors', path), `${path}.sectors`, (v, p) => {
        const s = obj(v, p);
        return {
          id: str(has(s, 'id', p), `${p}.id`),
          name: str(has(s, 'name', p), `${p}.name`),
          market_value: num(has(s, 'market_value', p), `${p}.market_value`),
          weight_bp: intOrNull(has(s, 'weight_bp', p), `${p}.weight_bp`),
          holdings: num(has(s, 'holdings', p), `${p}.holdings`),
        };
      }),
      holdings: list(has(o, 'holdings', path), `${path}.holdings`, holding),
      excluded: list(has(o, 'excluded', path), `${path}.excluded`, (v, p) => {
        const e = obj(v, p);
        return {
          instrument_id: str(has(e, 'instrument_id', p), `${p}.instrument_id`),
          symbol: strOrNull(has(e, 'symbol', p), `${p}.symbol`),
          reason: str(has(e, 'reason', p), `${p}.reason`),
        };
      }),
      correlation: correlation(has(o, 'correlation', path), `${path}.correlation`),
      benchmark: {
        instrument_id: strOrNull(has(bench, 'instrument_id', `${path}.benchmark`), `${path}.benchmark.instrument_id`),
        sessions: intOrNull(has(bench, 'sessions', `${path}.benchmark`), `${path}.benchmark.sessions`),
      },
      strength: strength(has(o, 'strength', path), `${path}.strength`),
      rules: {
        sector: str(has(rules, 'sector', rp), `${rp}.sector`),
        beta: str(has(rules, 'beta', rp), `${rp}.beta`),
        correlation: str(has(rules, 'correlation', rp), `${rp}.correlation`),
        day: str(has(rules, 'day', rp), `${rp}.day`),
        strength: str(has(rules, 'strength', rp), `${rp}.strength`),
      },
      row_defects: list(has(o, 'row_defects', path), `${path}.row_defects`, (v, p) => {
        const r = obj(v, p);
        return { table: str(has(r, 'table', p), `${p}.table`), key: str(has(r, 'key', p), `${p}.key`), reason: str(has(r, 'reason', p), `${p}.reason`) };
      }),
    };
  });
}
