/**
 * `ui.macro_panel.v1` — DESK-1018 §3.5 C5 매크로 패널: 금리(국고·회사채 · 미 국채 2·10년 · 2–10 차 · 13만기 곡선) · 환율·달러(USD/KRW ·
 * 연준 H.10 달러지수 · EUR·JPY·CNY·KRW) · 변동성(VIX · VKOSPI · K200 풋·콜 비율) · 원유(WTI · Brent, EIA) · 섹터 ETF(QQQ + SPDR 11) ·
 * 국장 업종 지수(KRIDX). 생산자 = `stock-surface` `GET /api/v1/macro-panel`(물질화 모델, `/ws/v1` 주제 `macro_panel` —
 * `surface_http/macro_panel.rs`).
 *
 * 규칙
 * - 값 · 변화 · 변화율 · 미니 선 · 낡음 판정은 모두 서버 값이다. 화면은 단위 변환과 그리기만 한다(새 점수 · 등급 없음).
 * - 값이 없으면 null + `<칸>_blank_reason`(응답 입구에서 문장으로). null 을 0 으로 바꾸지 않는다.
 * - 허용된 원천이 없는 항목(Cboe VIX 기간구조 · 구리 · BTC · 금 · CNN · SOX …)은 칸이 아니라 `omitted` 목록으로 온다 — 빈 칸으로 그리지 않는다.
 * - K200 옵션 구획(`k200_options`, DESK-1018 §5.6 — `surface_http/options_chain.rs`): KRX 일별 월물 정규장의 풋/콜(거래량 · 미결제약정),
 *   월물별 등가격 내재변동성 · 최대 미결제 행사가, 지수 팝오버(P-08)의 체인 표. 모든 값은 서버 계산이고 `attribution`("한국거래소 통계정보",
 *   KRX 약관 제10조③)을 이 값을 보이는 화면마다 그린다. 미국 주식옵션은 원천이 유료뿐이라 칸 자체가 없다(정민님 10-18).
 */
import {
  arr,
  boolOrNull,
  fail,
  dateOrNull,
  has,
  intOrNull,
  list,
  num,
  numOrNull,
  obj,
  oneOf,
  opt,
  parseEnvelope,
  str,
  strOrNull,
  timeOrNull,
  type Envelope,
  type Obj,
} from './guard';

export const MACRO_PANEL_SCHEMA = 'ui.macro_panel.v1';

export const MACRO_SECTIONS = ['RATES', 'FX', 'VOLATILITY', 'COMMODITIES', 'SECTOR_ETF', 'KR_SECTOR'] as const;
export type MacroSectionId = (typeof MACRO_SECTIONS)[number];
const KINDS = ['FEATURE', 'SPREAD', 'D1_LANE'] as const;
const MARKETS = ['KR', 'US'] as const;
const CADENCES = ['DAILY', 'WEEKLY_RELEASE', 'MONTHLY'] as const;
const SWEEP_STATUSES = ['LIVE', 'STALE', 'CLOSED', 'NOT_READY'] as const;

/** 지도 장중 스윕의 오늘 등락(스윕 대상 lane 만 — 아니면 change_pct = null + 사유). */
export interface MacroToday {
  change_pct: number | null;
  change_pct_blank_reason: string | null;
  received_at: string | null;
  status: (typeof SWEEP_STATUSES)[number] | null;
  status_reason: string | null;
  swept_as: string | null;
}

export interface MacroCell {
  id: string;
  kind: (typeof KINDS)[number];
  /** lane 칸만(선언 이름). */
  name: string | null;
  market: (typeof MARKETS)[number];
  source: string;
  cadence: (typeof CADENCES)[number];
  unit: string;
  value: number | null;
  value_blank_reason: string | null;
  /** 값이 말하는 날(시장 현지 날짜). */
  date: string | null;
  available_at: string | null;
  previous: number | null;
  previous_date: string | null;
  change: number | null;
  change_blank_reason: string | null;
  change_pct: number | null;
  change_pct_blank_reason: string | null;
  /** 마지막 20점 `[날짜, 값]`, 오래된 것 먼저. */
  points: [string, number][];
  stale: boolean | null;
  stale_blank_reason: string | null;
  stale_rule: string | null;
  stale_after_minutes: number | null;
  /** 2–10 차만: 계산에 쓴 두 칸. */
  inputs: string[];
  /** lane 칸만: 낡음 판정의 기준 lane. */
  benchmark: { id: string; date: string } | null;
  today: MacroToday | null;
}

export interface MacroSection {
  id: MacroSectionId;
  cells: MacroCell[];
  blank_reason: string | null;
}

export interface CurveTenor {
  id: string;
  months: number;
  value: number | null;
  value_blank_reason: string | null;
  date: string | null;
  previous: number | null;
  change: number | null;
  stale: boolean | null;
}

export interface MacroOmitted {
  code: string;
  items: string[];
  reason: string;
}

/** 풋/콜 비율 하나(풋 합 ÷ 콜 합, 서버 계산) — 값 없으면 null + 사유. */
export interface OptionRatio {
  value: number | null;
  value_blank_reason: string | null;
  put: number;
  call: number;
  /** 그 값(거래량·미결제약정)이 비어 더하지 못한 행 수. */
  rows_without_value: number;
  /** 콜 쪽 합이 적어(서버 THIN_CALL_SUM 100계약 미만) 표본이 적은 비율 — 값은 그대로(FIX-1021 B7). 싣지 않는 이전 서버면 null. */
  thin_sample: boolean | null;
}

/** 최대 미결제 행사가(한 옆). */
export interface OptionMaxOi {
  strike: number | null;
  strike_blank_reason: string | null;
  open_interest: number | null;
}

/** 월물 하나의 사실(서버 계산 — 판정 없음). */
export interface OptionExpiry {
  /** 월물 `YYYYMM`. */
  expiry: string;
  series: number;
  atm_strike: number | null;
  atm_strike_blank_reason: string | null;
  call_iv: number | null;
  call_iv_blank_reason: string | null;
  put_iv: number | null;
  put_iv_blank_reason: string | null;
  max_oi_call: OptionMaxOi;
  max_oi_put: OptionMaxOi;
  put_call_volume: OptionRatio;
  put_call_oi: OptionRatio;
  /** 최종거래일(KRX 규칙 — 그 달 둘째 목요일, 휴장이면 앞 개장일 · 배포 KR 거래일 달력, 서버 계산). 달력이 모르면 null + 사유. */
  expiry_date: string | null;
  expiry_date_blank_reason: string | null;
  /** 만기까지 남은 거래일(서버 계산 — 개장일이고 15:30 전이면 오늘 포함, 최종거래일 포함 · 그날 마감 뒤 0). 셀 수 없으면 null + 사유. */
  sessions_to_expiry: number | null;
  sessions_to_expiry_blank_reason: string | null;
}

/** 근월물 행사가마다 콜 · 풋 미결제약정(서버 `front_oi` — 행사가 오름차순, 미결제 막대의 원천). 값이 없으면 null + 사유. */
export interface FrontOi {
  expiry: string;
  rows: { strike: number; call_oi: number | null; call_oi_blank_reason: string | null; put_oi: number | null; put_oi_blank_reason: string | null }[];
}

/** 체인 표의 한 옆 칸. 그날 KRX 행이 없으면 `listed = false`. */
export interface OptionSide {
  listed: boolean;
  close: number | null;
  close_blank_reason: string | null;
  volume: number | null;
  volume_blank_reason: string | null;
  open_interest: number | null;
  open_interest_blank_reason: string | null;
  iv: number | null;
  iv_blank_reason: string | null;
}

export interface OptionChainRow {
  strike: number;
  atm: boolean;
  call: OptionSide;
  put: OptionSide;
}

/** 월물 하나의 체인 표(등가격 ± 행사가) — 지수 팝오버(P-08). */
export interface OptionChain {
  expiry: string;
  atm_strike: number | null;
  atm_strike_blank_reason: string | null;
  rows: OptionChainRow[];
  rows_blank_reason: string | null;
}

/** 옵션 해석 한 줄(서버 `reading.lines[]` — 고정 규칙 · 문장에 근거 숫자). 문장이 없으면 text = null + 사유. */
export interface OptionReadingLine {
  /** PUT_CALL_OI · PUT_CALL_DIVERGENCE · OI_WALLS · MAX_PAIN · IV_SKEW. */
  topic: string;
  /** 어느 숫자인지 — FRONT_MONTH(근월물) · ALL_MONTHS(전체 월물). */
  scope: string;
  text: string | null;
  text_blank_reason: string | null;
}

/** 옵션 해석(서버 `k200_options.reading` — options_chain.rs READING_RULE, 설명 전용 · 매매 판단에 쓰이지 않음). */
export interface OptionReading {
  rule: string;
  authority: string;
  front_month: string;
  lines: OptionReadingLine[];
}

/** K200 옵션 구획 — KRX 일별(한국거래소 통계정보). */
export interface K200Options {
  source: string;
  /** 화면에 그대로 그리는 출처 문구(KRX 약관 제10조③). */
  attribution: string;
  /** 더 새 달을 읽지 못해 이전 달을 보인 까닭(서버 문장, G2-T3 L9) — 건너뛴 달 없으면 · 그 전 서버면 null. */
  skipped_month: string | null;
  /** 체인이 말하는 거래일(KST). */
  session: string | null;
  session_blank_reason: string | null;
  available_at: string | null;
  /** 그날 코스피 200 종가(등가격의 기준). */
  underlying: number | null;
  underlying_blank_reason: string | null;
  scope: string;
  put_call_volume: OptionRatio | null;
  put_call_volume_blank_reason: string | null;
  put_call_oi: OptionRatio | null;
  put_call_oi_blank_reason: string | null;
  expiries: OptionExpiry[];
  chains: OptionChain[];
  /** 근월물 전 행사가 미결제(FIX-1021 B7). 싣지 않는 이전 서버 · 행이 없으면 null. */
  front_oi: FrontOi | null;
  /** 옵션 해석(정민님 2026-10-25 "옵션도 해석 필요"). 싣지 않는 이전 서버 · 세션이 없으면 null + 사유. */
  reading: OptionReading | null;
  reading_blank_reason: string | null;
  degraded_rows: number;
  stale: boolean | null;
  stale_blank_reason: string | null;
  /** 낡음 판정 규칙(`kr_daily` — 변동성 칸의 K200 풋·콜과 같은 규칙). */
  stale_rule: string | null;
}

export interface MacroPanelData {
  sections: MacroSection[];
  curve: { source: string; cadence: string; unit: string; tenors: CurveTenor[] };
  /** 요약 한 줄이 읽는 칸 id(서버 순서). */
  summary: string[];
  /** K200 옵션 구획(DESK-1018 §5.6). */
  k200_options: K200Options;
  omitted: MacroOmitted[];
  rules: Record<string, string>;
}

export type MacroPanelEnvelope = Envelope<typeof MACRO_PANEL_SCHEMA, MacroPanelData>;

const why = (o: Obj, key: string, path: string): string | null => strOrNull(opt(o, `${key}_blank_reason`) ?? null, `${path}.${key}_blank_reason`);

function points(value: unknown, path: string): [string, number][] {
  return arr(value, path).map((item, i) => {
    const p = `${path}[${i}]`;
    const pair = arr(item, p);
    return [str(pair[0], `${p}[0]`), num(pair[1], `${p}[1]`)];
  });
}

function today(value: unknown, path: string): MacroToday | null {
  if (value === undefined || value === null) return null;
  const o = obj(value, path);
  const status = opt(o, 'status');
  return {
    change_pct: numOrNull(has(o, 'change_pct', path), `${path}.change_pct`),
    change_pct_blank_reason: why(o, 'change_pct', path),
    received_at: timeOrNull(opt(o, 'received_at') ?? null, `${path}.received_at`),
    status: status === undefined || status === null ? null : oneOf(status, `${path}.status`, SWEEP_STATUSES),
    status_reason: strOrNull(opt(o, 'status_reason') ?? null, `${path}.status_reason`),
    swept_as: strOrNull(opt(o, 'swept_as') ?? null, `${path}.swept_as`),
  };
}

function cell(value: unknown, path: string): MacroCell {
  const o = obj(value, path);
  const bench = opt(o, 'benchmark');
  return {
    id: str(has(o, 'id', path), `${path}.id`),
    kind: oneOf(has(o, 'kind', path), `${path}.kind`, KINDS),
    name: strOrNull(opt(o, 'name') ?? null, `${path}.name`),
    market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
    source: str(has(o, 'source', path), `${path}.source`),
    cadence: oneOf(has(o, 'cadence', path), `${path}.cadence`, CADENCES),
    unit: str(has(o, 'unit', path), `${path}.unit`),
    value: numOrNull(has(o, 'value', path), `${path}.value`),
    value_blank_reason: why(o, 'value', path),
    date: dateOrNull(has(o, 'date', path), `${path}.date`),
    available_at: timeOrNull(opt(o, 'available_at') ?? null, `${path}.available_at`),
    previous: numOrNull(has(o, 'previous', path), `${path}.previous`),
    previous_date: dateOrNull(has(o, 'previous_date', path), `${path}.previous_date`),
    change: numOrNull(has(o, 'change', path), `${path}.change`),
    change_blank_reason: why(o, 'change', path),
    change_pct: numOrNull(has(o, 'change_pct', path), `${path}.change_pct`),
    change_pct_blank_reason: why(o, 'change_pct', path),
    points: points(has(o, 'points', path), `${path}.points`),
    stale: boolOrNull(has(o, 'stale', path), `${path}.stale`),
    stale_blank_reason: why(o, 'stale', path),
    stale_rule: strOrNull(opt(o, 'stale_rule') ?? null, `${path}.stale_rule`),
    stale_after_minutes: intOrNull(opt(o, 'stale_after_minutes') ?? null, `${path}.stale_after_minutes`),
    inputs: list(opt(o, 'inputs') ?? [], `${path}.inputs`, (v, p) => str(v, p)),
    benchmark:
      bench === undefined || bench === null
        ? null
        : (() => {
            const b = obj(bench, `${path}.benchmark`);
            return { id: str(has(b, 'id', `${path}.benchmark`), `${path}.benchmark.id`), date: str(has(b, 'date', `${path}.benchmark`), `${path}.benchmark.date`) };
          })(),
    today: today(opt(o, 'today'), `${path}.today`),
  };
}

function ratio(value: unknown, path: string): OptionRatio {
  const o = obj(value, path);
  return {
    value: numOrNull(has(o, 'value', path), `${path}.value`),
    value_blank_reason: why(o, 'value', path),
    put: num(has(o, 'put', path), `${path}.put`),
    call: num(has(o, 'call', path), `${path}.call`),
    rows_without_value: num(has(o, 'rows_without_value', path), `${path}.rows_without_value`),
    thin_sample: boolOrNull(opt(o, 'thin_sample') ?? null, `${path}.thin_sample`),
  };
}

function frontOi(value: unknown, path: string): FrontOi | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return {
    expiry: str(has(o, 'expiry', path), `${path}.expiry`),
    rows: list(has(o, 'rows', path), `${path}.rows`, (v, p) => {
      const r = obj(v, p);
      return {
        strike: num(has(r, 'strike', p), `${p}.strike`),
        call_oi: numOrNull(has(r, 'call_oi', p), `${p}.call_oi`),
        call_oi_blank_reason: why(r, 'call_oi', p),
        put_oi: numOrNull(has(r, 'put_oi', p), `${p}.put_oi`),
        put_oi_blank_reason: why(r, 'put_oi', p),
      };
    }),
  };
}

const ratioOrNull = (value: unknown, path: string): OptionRatio | null => (value === null ? null : ratio(value, path));

function maxOi(value: unknown, path: string): OptionMaxOi {
  const o = obj(value, path);
  return {
    strike: numOrNull(has(o, 'strike', path), `${path}.strike`),
    strike_blank_reason: why(o, 'strike', path),
    open_interest: numOrNull(has(o, 'open_interest', path), `${path}.open_interest`),
  };
}

function flag(value: unknown, path: string): boolean {
  const b = boolOrNull(value, path);
  if (b === null) fail(path, '불리언', value);
  return b;
}

function side(value: unknown, path: string): OptionSide {
  const o = obj(value, path);
  const cell = (key: 'close' | 'volume' | 'open_interest' | 'iv') => numOrNull(has(o, key, path), `${path}.${key}`);
  return {
    listed: flag(has(o, 'listed', path), `${path}.listed`),
    close: cell('close'),
    close_blank_reason: why(o, 'close', path),
    volume: cell('volume'),
    volume_blank_reason: why(o, 'volume', path),
    open_interest: cell('open_interest'),
    open_interest_blank_reason: why(o, 'open_interest', path),
    iv: cell('iv'),
    iv_blank_reason: why(o, 'iv', path),
  };
}

/** `k200_options.reading` — 서버 문장 그대로(화면은 문장을 짓지 않는다). 없으면(이전 서버 · 세션 없음) null. */
function optionReading(value: unknown, path: string): OptionReading | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return {
    rule: str(has(o, 'rule', path), `${path}.rule`),
    authority: str(has(o, 'authority', path), `${path}.authority`),
    front_month: str(has(o, 'front_month', path), `${path}.front_month`),
    lines: list(has(o, 'lines', path), `${path}.lines`, (v, p) => {
      const l = obj(v, p);
      return {
        topic: str(has(l, 'topic', p), `${p}.topic`),
        scope: str(has(l, 'scope', p), `${p}.scope`),
        text: strOrNull(has(l, 'text', p), `${p}.text`),
        text_blank_reason: why(l, 'text', p),
      };
    }),
  };
}

/** 월물 최종거래일 칸을 싣지 않는 이전 서버의 사유(화면이 날짜를 계산하지 않는다). */
const OLD_SERVER_EXPIRY = '이 서버 판이 최종거래일·만기까지 거래일을 싣지 않음';

/** `data.k200_options` — 서버 계산 그대로(화면은 배치·단위 표기만). */
export function parseK200Options(value: unknown, path: string): K200Options {
  const o = obj(value, path);
  return {
    source: str(has(o, 'source', path), `${path}.source`),
    attribution: str(has(o, 'attribution', path), `${path}.attribution`),
    skipped_month: strOrNull(opt(o, 'skipped_month'), `${path}.skipped_month`),
    session: dateOrNull(has(o, 'session', path), `${path}.session`),
    session_blank_reason: why(o, 'session', path),
    available_at: timeOrNull(has(o, 'available_at', path), `${path}.available_at`),
    underlying: numOrNull(has(o, 'underlying', path), `${path}.underlying`),
    underlying_blank_reason: why(o, 'underlying', path),
    scope: str(has(o, 'scope', path), `${path}.scope`),
    put_call_volume: ratioOrNull(has(o, 'put_call_volume', path), `${path}.put_call_volume`),
    put_call_volume_blank_reason: why(o, 'put_call_volume', path),
    put_call_oi: ratioOrNull(has(o, 'put_call_oi', path), `${path}.put_call_oi`),
    put_call_oi_blank_reason: why(o, 'put_call_oi', path),
    expiries: list(has(o, 'expiries', path), `${path}.expiries`, (v, p) => {
      const e = obj(v, p);
      return {
        expiry: str(has(e, 'expiry', p), `${p}.expiry`),
        series: num(has(e, 'series', p), `${p}.series`),
        atm_strike: numOrNull(has(e, 'atm_strike', p), `${p}.atm_strike`),
        atm_strike_blank_reason: why(e, 'atm_strike', p),
        call_iv: numOrNull(has(e, 'call_iv', p), `${p}.call_iv`),
        call_iv_blank_reason: why(e, 'call_iv', p),
        put_iv: numOrNull(has(e, 'put_iv', p), `${p}.put_iv`),
        put_iv_blank_reason: why(e, 'put_iv', p),
        max_oi_call: maxOi(has(e, 'max_oi_call', p), `${p}.max_oi_call`),
        max_oi_put: maxOi(has(e, 'max_oi_put', p), `${p}.max_oi_put`),
        put_call_volume: ratio(has(e, 'put_call_volume', p), `${p}.put_call_volume`),
        put_call_oi: ratio(has(e, 'put_call_oi', p), `${p}.put_call_oi`),
        // 싣지 않는 이전 서버 — null + 그 사유.
        expiry_date: dateOrNull(opt(e, 'expiry_date') ?? null, `${p}.expiry_date`),
        expiry_date_blank_reason: Object.hasOwn(e, 'expiry_date') ? why(e, 'expiry_date', p) : OLD_SERVER_EXPIRY,
        sessions_to_expiry: intOrNull(opt(e, 'sessions_to_expiry') ?? null, `${p}.sessions_to_expiry`),
        sessions_to_expiry_blank_reason: Object.hasOwn(e, 'sessions_to_expiry') ? why(e, 'sessions_to_expiry', p) : OLD_SERVER_EXPIRY,
      };
    }),
    chains: list(has(o, 'chains', path), `${path}.chains`, (v, p) => {
      const c = obj(v, p);
      return {
        expiry: str(has(c, 'expiry', p), `${p}.expiry`),
        atm_strike: numOrNull(has(c, 'atm_strike', p), `${p}.atm_strike`),
        atm_strike_blank_reason: why(c, 'atm_strike', p),
        rows: list(has(c, 'rows', p), `${p}.rows`, (x, q) => {
          const r = obj(x, q);
          return {
            strike: num(has(r, 'strike', q), `${q}.strike`),
            atm: flag(has(r, 'atm', q), `${q}.atm`),
            call: side(has(r, 'call', q), `${q}.call`),
            put: side(has(r, 'put', q), `${q}.put`),
          };
        }),
        rows_blank_reason: why(c, 'rows', p),
      };
    }),
    front_oi: frontOi(opt(o, 'front_oi'), `${path}.front_oi`),
    reading: optionReading(opt(o, 'reading'), `${path}.reading`),
    reading_blank_reason: why(o, 'reading', path),
    degraded_rows: num(has(o, 'degraded_rows', path), `${path}.degraded_rows`),
    stale: boolOrNull(has(o, 'stale', path), `${path}.stale`),
    stale_blank_reason: why(o, 'stale', path),
    stale_rule: strOrNull(has(o, 'stale_rule', path), `${path}.stale_rule`),
  };
}

export function parseMacroPanel(raw: unknown): MacroPanelEnvelope {
  return parseEnvelope(raw, MACRO_PANEL_SCHEMA, (value, path) => {
    const o = obj(value, path);
    const curve = obj(has(o, 'curve', path), `${path}.curve`);
    const cp = `${path}.curve`;
    const rules = obj(has(o, 'rules', path), `${path}.rules`);
    return {
      sections: list(has(o, 'sections', path), `${path}.sections`, (v, p) => {
        const s = obj(v, p);
        return {
          id: oneOf(has(s, 'id', p), `${p}.id`, MACRO_SECTIONS),
          cells: list(has(s, 'cells', p), `${p}.cells`, cell),
          blank_reason: strOrNull(opt(s, 'blank_reason') ?? null, `${p}.blank_reason`),
        };
      }),
      curve: {
        source: str(has(curve, 'source', cp), `${cp}.source`),
        cadence: str(has(curve, 'cadence', cp), `${cp}.cadence`),
        unit: str(has(curve, 'unit', cp), `${cp}.unit`),
        tenors: list(has(curve, 'tenors', cp), `${cp}.tenors`, (v, p) => {
          const t = obj(v, p);
          return {
            id: str(has(t, 'id', p), `${p}.id`),
            months: num(has(t, 'months', p), `${p}.months`),
            value: numOrNull(has(t, 'value', p), `${p}.value`),
            value_blank_reason: why(t, 'value', p),
            date: dateOrNull(has(t, 'date', p), `${p}.date`),
            previous: numOrNull(has(t, 'previous', p), `${p}.previous`),
            change: numOrNull(has(t, 'change', p), `${p}.change`),
            stale: boolOrNull(has(t, 'stale', p), `${p}.stale`),
          };
        }),
      },
      summary: list(has(o, 'summary', path), `${path}.summary`, (v, p) => str(v, p)),
      k200_options: parseK200Options(has(o, 'k200_options', path), `${path}.k200_options`),
      omitted: list(has(o, 'omitted', path), `${path}.omitted`, (v, p) => {
        const m = obj(v, p);
        return {
          code: str(has(m, 'code', p), `${p}.code`),
          items: list(has(m, 'items', p), `${p}.items`, (x, q) => str(x, q)),
          reason: str(has(m, 'reason', p), `${p}.reason`),
        };
      }),
      rules: Object.fromEntries(Object.entries(rules).map(([k, v]) => [k, str(v, `${path}.rules.${k}`)])),
    };
  });
}

// ─────────────────────────────── 그리기 보조(판정 없음) ───────────────────────────────

/** id → 칸(요약 한 줄이 서버가 고른 id 로 찾는다). */
export function cellsById(data: MacroPanelData): Map<string, MacroCell> {
  const out = new Map<string, MacroCell>();
  for (const s of data.sections) for (const c of s.cells) out.set(c.id, c);
  return out;
}

/** `YYYYMM` → "2026년 11월물"(다른 모양은 그대로). */
export function expiryText(expiry: string): string {
  return /^\d{6}$/.test(expiry) ? `${expiry.slice(0, 4)}년 ${Number(expiry.slice(4))}월물` : expiry;
}

/** 미니 선의 SVG 경로(배치 기하만 — 값은 서버 점 그대로). 점이 둘 미만이면 null. */
export function sparkPath(pts: readonly [string, number][], width: number, height: number): string | null {
  if (pts.length < 2) return null;
  const values = pts.map(([, v]) => v);
  const lo = Math.min(...values);
  const hi = Math.max(...values);
  const span = hi - lo || 1;
  const step = width / (pts.length - 1);
  return values.map((v, i) => `${i === 0 ? 'M' : 'L'}${(i * step).toFixed(1)},${(height - ((v - lo) / span) * height).toFixed(1)}`).join(' ');
}
