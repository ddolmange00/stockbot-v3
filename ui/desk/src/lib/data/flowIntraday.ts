/**
 * `ui.instrument_flow_intraday.v1` — DESK-1018 §3.5 C6 장중 수급 패널(종목 하나): 국장 외국계 창구 순매수 · 프로그램 순매수 · 추정 가집계
 * (`investor_intraday.v1`), 체결강도와 체결 주도 거래량(분 단위, `trade_flow.v1`), 대량체결 테이프(`trade_prints_large.v1`), 10단 잔량 변화
 * (`quotes.v3`). 미장 = 같은 화면에서 시장이 원천을 가진 것만(투자자 유형별 = 시장 미지원, FINRA 공매도 = 원천 정지 사유).
 * 생산자 = `stock-surface` `GET /api/v1/instrument/flow-intraday?market=&symbol=`(요청 때 읽음 — `surface_http/analysis/flow_intraday.rs`).
 * WS 주제가 없어 화면이 보이는 동안 15초마다 다시 묻는다(바뀌지 않았으면 304 — 본문에 요청 시각이 없다).
 *
 * 규칙
 * - 모든 수 · 판정(상태 · 대량 여부 · 매수/매도 주도)은 서버 값. 화면은 단위 표기와 배치만 한다.
 * - 프로그램 금액 단위 = 원(`amount_unit = 'KRW'`, 근거 `amount_unit_basis` — 서버가 저장 행으로 잼). 금액 = 서버 정수(`*_amount_krw`), 화면은 억 표기만.
 *   옛 서버(단위 null)면 원문(`net_amount_raw`)만 — 돈으로 보이지 않는다.
 * - 체결 주도 방향(매수/매도)과 투자자 유형(외국계 · 프로그램)은 다른 축이다 — 같은 색 · 같은 줄에 섞지 않는다.
 */
import { arr, boolOrNull, fail, has, intOrNull, list, num, numOrNull, obj, opt, parseEnvelope, str, strOrNull, timeOrNull, type Envelope, type Obj } from './guard';

export const FLOW_INTRADAY_SCHEMA = 'ui.instrument_flow_intraday.v1';
/** 정규장 동안 다시 묻는 주기(WS 주제 없음 — 알림 센터와 같은 15초, 바뀌지 않았으면 304). */
export const FLOW_INTRADAY_POLL_MS = 15_000;
/** 정규장 밖(마지막 세션 기록 — 거의 바뀌지 않는다) 다시 묻는 주기: 세션이 열리면 늦어도 이만큼 뒤 장중 주기로. */
export const FLOW_INTRADAY_IDLE_POLL_MS = 300_000;

export const FLOW_STATUSES = ['LIVE', 'STALE', 'CLOSED', 'NOT_READY', 'ERROR', 'NOT_STREAMED', 'NO_LADDER', 'NOT_IN_MARKET', 'SOURCE_STOPPED', 'NOT_IN_PANEL'] as const;
export type FlowStatus = (typeof FLOW_STATUSES)[number];

/** 블록 공통 머리. */
export interface FlowHead {
  status: FlowStatus;
  /** 상태가 LIVE 가 아닌 까닭(정규장 밖 · 폴링 멈춤). */
  status_reason: string | null;
  /** 블록이 읽은 세션(시장 현지 날짜). */
  date: string | null;
  as_of: string | null;
  /** 블록 전체가 비었을 때의 사유. */
  blank_reason: string | null;
}

export interface InvestorLine {
  slot: string;
  time: string;
  at: string | null;
  net_qty: number | null;
  net_qty_change: number | null;
  buy_qty: number | null;
  sell_qty: number | null;
  /** 프로그램만 — KIS 원문 텍스트. */
  net_amount_raw: string | null;
  /** 프로그램만 — 순매수 금액(원, 서버 정수). 옛 서버 = null. */
  net_amount_krw: number | null;
  /** 프로그램만 — 매수 · 매도 금액(원). */
  buy_amount_krw: number | null;
  sell_amount_krw: number | null;
}

export interface EstimatePoint {
  /** KIS 입력 구분 코드 그대로(시각이 아니다). */
  slot: string;
  received_at: string | null;
  foreign_net_qty: number | null;
  institution_net_qty: number | null;
  sum_net_qty: number | null;
}

export interface InvestorBlock extends FlowHead {
  foreign_member: InvestorLine[];
  program: InvestorLine[];
  estimate: EstimatePoint[];
  amount_unit: string | null;
  /** 단위를 어떻게 알았는지(서버 문장). */
  amount_unit_basis: string | null;
  /** 옛 서버 — 단위 미확인 사유. */
  amount_unit_blank_reason: string | null;
}

export interface StrengthBlock extends FlowHead {
  side_source: string | null;
  /** 미장 BIVL/ASVL 증분 방향 = [U] 미검증. */
  direction_unverified: boolean;
  /** `[시각, 체결강도|null, 매수, 매도, 방향 없음, 체결 수]`. */
  minutes: [string, number | null, number, number, number, number][];
  cttr_last: string | null;
  cttr_last_blank_reason: string | null;
  buy_ratio_session: string | null;
  buy_ratio_session_blank_reason: string | null;
}

export interface LargePrint {
  at: string | null;
  time: string;
  price: string;
  qty: number;
  amount: string;
  side: string;
  side_source: string;
  rule: string;
}

export interface PrintsBlock extends FlowHead {
  rule: { floor: string; currency: string; relative_multiple: string; relative_min_prints: number } | null;
  counts: { buy: number; sell: number; none: number; net: number } | null;
  rows: LargePrint[];
  cut: number;
}

export interface HeatRow {
  time: string;
  best_bid: string | null;
  best_ask: string | null;
  bid: (number | null)[];
  ask: (number | null)[];
}

export interface DepthBlock extends FlowHead {
  levels: number | null;
  bid_total: number | null;
  ask_total: number | null;
  /** `[시각, 매수 잔량, 매도 잔량, 매수 증감, 매도 증감]`. */
  minutes: [string, number | null, number | null, number | null, number | null][];
  heatmap: HeatRow[];
}

export interface FlowSummary {
  foreign_member_net_qty: number | null;
  program_net_qty: number | null;
  /** 마지막 회차 프로그램 순매수 금액(원). 옛 서버 = null. */
  program_net_amount_krw: number | null;
  cttr_last: string | null;
  buy_ratio_session: string | null;
  large_buy: number | null;
  large_sell: number | null;
  large_net: number | null;
  reasons: Record<string, string | null>;
}

export interface FlowIntradayData {
  market: 'KR' | 'US';
  symbol: string;
  session_state: string | null;
  in_session: boolean;
  summary: FlowSummary;
  investor: InvestorBlock;
  strength: StrengthBlock;
  large_prints: PrintsBlock;
  depth: DepthBlock;
  short_volume: FlowHead;
  gaps: { field: string; code: string; reason: string }[];
  rules: Record<string, string>;
}

export type FlowIntradayEnvelope = Envelope<typeof FLOW_INTRADAY_SCHEMA, FlowIntradayData>;

const s = (o: Obj, key: string, path: string): string | null => strOrNull(opt(o, key) ?? null, `${path}.${key}`);
const n = (o: Obj, key: string, path: string): number | null => numOrNull(opt(o, key) ?? null, `${path}.${key}`);
/** 부호 있는 정수 또는 null(순매수는 음수일 수 있다 — `intOrNull` 은 0 이상만). */
function sint(value: unknown, path: string): number | null {
  const v = numOrNull(value, path);
  if (v !== null && !Number.isInteger(v)) fail(path, '정수 또는 null', value);
  return v;
}

function head(o: Obj, path: string): FlowHead {
  const status = str(has(o, 'status', path), `${path}.status`);
  if (!(FLOW_STATUSES as readonly string[]).includes(status)) fail(`${path}.status`, FLOW_STATUSES.join('|'), status);
  return {
    status: status as FlowStatus,
    status_reason: s(o, 'status_reason', path),
    date: s(o, 'date', path),
    as_of: timeOrNull(opt(o, 'as_of') ?? null, `${path}.as_of`),
    blank_reason: s(o, 'blank_reason', path),
  };
}

function line(value: unknown, path: string): InvestorLine {
  const o = obj(value, path);
  return {
    slot: str(has(o, 'slot', path), `${path}.slot`),
    time: str(has(o, 'time', path), `${path}.time`),
    at: timeOrNull(opt(o, 'at') ?? null, `${path}.at`),
    net_qty: sint(has(o, 'net_qty', path), `${path}.net_qty`),
    net_qty_change: sint(opt(o, 'net_qty_change') ?? null, `${path}.net_qty_change`),
    buy_qty: sint(opt(o, 'buy_qty') ?? null, `${path}.buy_qty`),
    sell_qty: sint(opt(o, 'sell_qty') ?? null, `${path}.sell_qty`),
    net_amount_raw: s(o, 'net_amount_raw', path),
    net_amount_krw: sint(opt(o, 'net_amount_krw') ?? null, `${path}.net_amount_krw`),
    buy_amount_krw: sint(opt(o, 'buy_amount_krw') ?? null, `${path}.buy_amount_krw`),
    sell_amount_krw: sint(opt(o, 'sell_amount_krw') ?? null, `${path}.sell_amount_krw`),
  };
}

function investor(value: unknown, path: string): InvestorBlock {
  const o = obj(value, path);
  return {
    ...head(o, path),
    foreign_member: list(opt(o, 'foreign_member') ?? [], `${path}.foreign_member`, line),
    program: list(opt(o, 'program') ?? [], `${path}.program`, line),
    estimate: list(opt(o, 'estimate') ?? [], `${path}.estimate`, (v, p) => {
      const e = obj(v, p);
      return {
        slot: str(has(e, 'slot', p), `${p}.slot`),
        received_at: timeOrNull(opt(e, 'received_at') ?? null, `${p}.received_at`),
        foreign_net_qty: sint(opt(e, 'foreign_net_qty') ?? null, `${p}.foreign_net_qty`),
        institution_net_qty: sint(opt(e, 'institution_net_qty') ?? null, `${p}.institution_net_qty`),
        sum_net_qty: sint(opt(e, 'sum_net_qty') ?? null, `${p}.sum_net_qty`),
      };
    }),
    amount_unit: s(o, 'amount_unit', path),
    amount_unit_basis: s(o, 'amount_unit_basis', path),
    amount_unit_blank_reason: s(o, 'amount_unit_blank_reason', path),
  };
}

function strength(value: unknown, path: string): StrengthBlock {
  const o = obj(value, path);
  return {
    ...head(o, path),
    side_source: s(o, 'side_source', path),
    direction_unverified: boolOrNull(opt(o, 'direction_unverified') ?? null, `${path}.direction_unverified`) ?? false,
    minutes: arr(opt(o, 'minutes') ?? [], `${path}.minutes`).map((item, i) => {
      const p = `${path}.minutes[${i}]`;
      const r = arr(item, p);
      return [str(r[0], `${p}[0]`), numOrNull(r[1], `${p}[1]`), num(r[2], `${p}[2]`), num(r[3], `${p}[3]`), num(r[4], `${p}[4]`), num(r[5], `${p}[5]`)];
    }),
    cttr_last: s(o, 'cttr_last', path),
    cttr_last_blank_reason: s(o, 'cttr_last_blank_reason', path),
    buy_ratio_session: s(o, 'buy_ratio_session', path),
    buy_ratio_session_blank_reason: s(o, 'buy_ratio_session_blank_reason', path),
  };
}

function prints(value: unknown, path: string): PrintsBlock {
  const o = obj(value, path);
  const rule = opt(o, 'rule');
  const counts = opt(o, 'counts');
  return {
    ...head(o, path),
    rule:
      rule === undefined || rule === null
        ? null
        : (() => {
            const r = obj(rule, `${path}.rule`);
            const p = `${path}.rule`;
            return {
              floor: str(has(r, 'floor', p), `${p}.floor`),
              currency: str(has(r, 'currency', p), `${p}.currency`),
              relative_multiple: str(has(r, 'relative_multiple', p), `${p}.relative_multiple`),
              relative_min_prints: num(has(r, 'relative_min_prints', p), `${p}.relative_min_prints`),
            };
          })(),
    counts:
      counts === undefined || counts === null
        ? null
        : (() => {
            const c = obj(counts, `${path}.counts`);
            const p = `${path}.counts`;
            return { buy: num(has(c, 'buy', p), `${p}.buy`), sell: num(has(c, 'sell', p), `${p}.sell`), none: num(has(c, 'none', p), `${p}.none`), net: num(has(c, 'net', p), `${p}.net`) };
          })(),
    rows: list(opt(o, 'rows') ?? [], `${path}.rows`, (v, p) => {
      const r = obj(v, p);
      return {
        at: timeOrNull(opt(r, 'at') ?? null, `${p}.at`),
        time: str(has(r, 'time', p), `${p}.time`),
        price: str(has(r, 'price', p), `${p}.price`),
        qty: num(has(r, 'qty', p), `${p}.qty`),
        amount: str(has(r, 'amount', p), `${p}.amount`),
        side: str(has(r, 'side', p), `${p}.side`),
        side_source: str(has(r, 'side_source', p), `${p}.side_source`),
        rule: str(has(r, 'rule', p), `${p}.rule`),
      };
    }),
    cut: intOrNull(opt(o, 'cut') ?? null, `${path}.cut`) ?? 0,
  };
}

function depth(value: unknown, path: string): DepthBlock {
  const o = obj(value, path);
  const cells = (v: unknown, p: string): (number | null)[] => arr(v, p).map((x, i) => numOrNull(x, `${p}[${i}]`));
  return {
    ...head(o, path),
    levels: n(o, 'levels', path),
    bid_total: n(o, 'bid_total', path),
    ask_total: n(o, 'ask_total', path),
    minutes: arr(opt(o, 'minutes') ?? [], `${path}.minutes`).map((item, i) => {
      const p = `${path}.minutes[${i}]`;
      const r = arr(item, p);
      return [str(r[0], `${p}[0]`), numOrNull(r[1], `${p}[1]`), numOrNull(r[2], `${p}[2]`), numOrNull(r[3], `${p}[3]`), numOrNull(r[4], `${p}[4]`)];
    }),
    heatmap: list(opt(o, 'heatmap') ?? [], `${path}.heatmap`, (v, p) => {
      const h = obj(v, p);
      return {
        time: str(has(h, 'time', p), `${p}.time`),
        best_bid: s(h, 'best_bid', p),
        best_ask: s(h, 'best_ask', p),
        bid: cells(has(h, 'bid', p), `${p}.bid`),
        ask: cells(has(h, 'ask', p), `${p}.ask`),
      };
    }),
  };
}

const SUMMARY_KEYS = ['foreign_member_net_qty', 'program_net_qty', 'program_net_amount_krw', 'cttr_last', 'buy_ratio_session', 'large_buy', 'large_sell', 'large_net'] as const;

export function parseFlowIntraday(raw: unknown): FlowIntradayEnvelope {
  return parseEnvelope(raw, FLOW_INTRADAY_SCHEMA, (value, path) => {
    const o = obj(value, path);
    const m = str(has(o, 'market', path), `${path}.market`);
    if (m !== 'KR' && m !== 'US') fail(`${path}.market`, 'KR|US', m);
    const sm = obj(has(o, 'summary', path), `${path}.summary`);
    const sp = `${path}.summary`;
    const reasons: Record<string, string | null> = {};
    for (const k of SUMMARY_KEYS) reasons[k] = s(sm, `${k}_blank_reason`, sp);
    const rules = obj(has(o, 'rules', path), `${path}.rules`);
    return {
      market: m,
      symbol: str(has(o, 'symbol', path), `${path}.symbol`),
      session_state: s(o, 'session_state', path),
      in_session: boolOrNull(has(o, 'in_session', path), `${path}.in_session`) ?? false,
      summary: {
        foreign_member_net_qty: n(sm, 'foreign_member_net_qty', sp),
        program_net_qty: n(sm, 'program_net_qty', sp),
        program_net_amount_krw: sint(opt(sm, 'program_net_amount_krw') ?? null, `${sp}.program_net_amount_krw`),
        cttr_last: s(sm, 'cttr_last', sp),
        buy_ratio_session: s(sm, 'buy_ratio_session', sp),
        large_buy: n(sm, 'large_buy', sp),
        large_sell: n(sm, 'large_sell', sp),
        large_net: n(sm, 'large_net', sp),
        reasons,
      },
      investor: investor(has(o, 'investor', path), `${path}.investor`),
      strength: strength(has(o, 'strength', path), `${path}.strength`),
      large_prints: prints(has(o, 'large_prints', path), `${path}.large_prints`),
      depth: depth(has(o, 'depth', path), `${path}.depth`),
      short_volume: head(obj(has(o, 'short_volume', path), `${path}.short_volume`), `${path}.short_volume`),
      gaps: list(has(o, 'gaps', path), `${path}.gaps`, (v, p) => {
        const g = obj(v, p);
        return { field: str(has(g, 'field', p), `${p}.field`), code: str(has(g, 'code', p), `${p}.code`), reason: str(has(g, 'reason', p), `${p}.reason`) };
      }),
      rules: Object.fromEntries(Object.entries(rules).map(([k, v]) => [k, str(v, `${path}.rules.${k}`)])),
    };
  });
}

// ─────────────────────────────── 그리기 보조(판정 없음) ───────────────────────────────

/** 주 수를 짧게(만주 단위 — 표기만, 값은 서버 정수). */
export function sharesText(q: number | null): string {
  if (q === null) return '—';
  const sign = q > 0 ? '+' : q < 0 ? '−' : '';
  const a = Math.abs(q);
  if (a >= 10_000) return `${sign}${(a / 10_000).toFixed(1)}만주`;
  return `${sign}${a.toLocaleString('ko-KR')}주`;
}

/** 열지도 칸의 농도(0–1) — 그 창의 가장 큰 절대 증감 대비(배치 기하만). */
export function heatScale(rows: readonly HeatRow[]): number {
  let max = 0;
  for (const r of rows) for (const v of [...r.bid, ...r.ask]) if (v !== null && Math.abs(v) > max) max = Math.abs(v);
  return max;
}
