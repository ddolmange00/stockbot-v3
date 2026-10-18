/**
 * 자동매매 · 모의투자 탭의 계약 몫(2026-10-04 대표님 "자동매매 페이지 안에 탭 하나 신설해서 모의투자 현황").
 *
 * 원천 = §16 `ui.runtime_account.v1` 그대로. 서버가 시장마다 `accounts[]`(계좌 · 실행 장소 `venue_kind` · 저장된 실행 모드와 그 근거)를
 * 싣고, `?account=` 로 그 계좌의 장부를 요청 때 읽는다. 이 파일은 그 필드를 읽기만 한다 — 어느 계좌가 모의 계좌인지는 서버의
 * `venue_kind`(실행 모드 저장값에서 정함) 그대로이고, 이름 모양으로 추측하지 않는다. 브로커 쪽 값(주문가능현금 · 브로커 주문번호 ·
 * 브로커에만 있는 주문 · 장부 불일치)은 서버가 자리를 선언하고 값이 없으면 `null` + `gaps[]` 사유를 보낸다 — 화면은 그 줄만 그린다.
 *
 * 2단계(DESK2): 모의 venue 상태 · 브로커 현금 · 확인 필요 주문 · 대사 불일치 · 대회 수상 조건은 `ui.runtime_paper.v1`, Shadow 대
 * 모의 비교는 `ui.runtime_venue_compare.v1` — 둘 다 서버가 계산하고 화면은 표기만 한다(아래 절).
 */
import { boolOrNull, fail, has, list, num, obj, oneOf, opt, parseEnvelope, str, strOrNull, timeOrNull, type Envelope, type Obj } from '../../data/guard';
import { decimal, decimalOrNull, parseRuntimeAccount, type RuntimeAccountEnvelope, type RuntimeMarket } from '../../data/runtime';
import { say } from '../../glossary';
import { decimalText, moneyText } from './view';

/** 모의투자 계좌의 실행 장소(서버 `venue_kind`). */
export const PAPER_VENUE = 'KIS_PAPER';

/** 시장 계좌 한 줄(`accounts[]`). */
export interface VenueAccount {
  market: RuntimeMarket;
  account_id: string;
  venue_kind: string;
  execution_mode: string | null;
  execution_mode_source: string | null;
  blank_reason: string | null;
}

/** 브로커 쪽 값의 자리(`broker`) — 모의·실계좌만, Shadow 장부는 `null`. */
export interface BrokerBlock {
  broker_cash: string | null;
  broker_cash_as_of: string | null;
  broker_order_id: unknown;
  unknown_orders: unknown;
  reconcile_divergence: unknown;
}

/** 계좌 선택 몫 — `accounts` 가 없으면(이 필드를 싣기 전 서버) `null`. */
export interface AccountSelection {
  account_id: string | null;
  accounts: VenueAccount[] | null;
  broker: BrokerBlock | null;
  broker_blank_reason: string | null;
}

function parseVenueAccount(market: RuntimeMarket) {
  return (value: unknown, path: string): VenueAccount => {
    const o = obj(value, path);
    return {
      market,
      account_id: str(has(o, 'account_id', path), `${path}.account_id`),
      venue_kind: str(has(o, 'venue_kind', path), `${path}.venue_kind`),
      execution_mode: strOrNull(has(o, 'execution_mode', path), `${path}.execution_mode`),
      execution_mode_source: strOrNull(has(o, 'execution_mode_source', path), `${path}.execution_mode_source`),
      blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
    };
  };
}

function parseBroker(value: unknown, path: string): BrokerBlock | null {
  if (value === null || value === undefined) return null;
  const o: Obj = obj(value, path);
  return {
    broker_cash: strOrNull(has(o, 'broker_cash', path), `${path}.broker_cash`),
    broker_cash_as_of: timeOrNull(has(o, 'broker_cash_as_of', path), `${path}.broker_cash_as_of`),
    broker_order_id: has(o, 'broker_order_id', path),
    unknown_orders: has(o, 'unknown_orders', path),
    reconcile_divergence: has(o, 'reconcile_divergence', path),
  };
}

/** 봉투 원문의 계좌 선택 몫(§16 가드가 버리는 필드라 여기서 따로 읽는다). */
export function parseSelection(raw: unknown, market: RuntimeMarket): AccountSelection {
  const data = obj(has(obj(raw, '$'), 'data', '$'), '$.data');
  const accounts = opt(data, 'accounts');
  return {
    account_id: strOrNull(opt(data, 'account_id') ?? null, '$.data.account_id'),
    accounts: accounts === undefined || accounts === null ? null : list(accounts, '$.data.accounts', parseVenueAccount(market)),
    broker: parseBroker(opt(data, 'broker'), '$.data.broker'),
    broker_blank_reason: strOrNull(opt(data, 'broker_blank_reason') ?? null, '$.data.broker_blank_reason'),
  };
}

/** 계좌 하나의 장부 응답 — §16 가드 + 계좌 선택 몫. */
export interface PaperBook {
  env: RuntimeAccountEnvelope;
  selection: AccountSelection;
}

export function parsePaperBook(raw: unknown): PaperBook {
  const env = parseRuntimeAccount(raw);
  return { env, selection: parseSelection(raw, env.data.market) };
}

/** 시장 계좌 목록 응답(기본 = 그 시장 Shadow 계좌의 모델) — 목록만 쓴다. */
export function parseAccountList(raw: unknown): AccountSelection {
  const env = parseRuntimeAccount(raw);
  return parseSelection(raw, env.data.market);
}

/** `ui.runtime_account.v1` 주소 — `account` 가 있으면 그 계좌(요청 때 읽음). */
export function accountPath(market: RuntimeMarket, account?: string): string {
  const q = new URLSearchParams({ market });
  if (account !== undefined) q.set('account', account);
  return `/api/v1/runtime/account?${q}`;
}

/** 두 시장 목록에서 모의투자 계좌(서버 `venue_kind` 가 KIS_PAPER)만, 시장 순서대로. */
export function paperAccounts(lists: readonly (readonly VenueAccount[])[]): VenueAccount[] {
  return lists.flat().filter((a) => a.venue_kind === PAPER_VENUE);
}

/** 실행 장소를 서버가 정하지 못한 계좌(사유는 서버 값) — 모의 계좌일 수도 있어 숨기지 않는다. */
export function undeterminedAccounts(lists: readonly (readonly VenueAccount[])[]): VenueAccount[] {
  return lists.flat().filter((a) => a.venue_kind === 'UNKNOWN');
}

/** 실행 장소 자연어(용어집 `venue`) — 모르는 값은 코드 그대로. */
export function venueWord(kind: string): string {
  return say('venue', kind, kind);
}

const MODE_SOURCE_WORD: Readonly<Record<string, string>> = {
  ORDERS: '이 계좌 주문 기록',
  RUNTIME_HEARTBEAT: '러너 heartbeat',
  SHADOW_CONFIG: '배포 설정의 모의 venue 선언',
};

/** 실행 모드를 정한 근거 자연어. */
export function modeSourceWord(source: string | null): string | null {
  return source === null ? null : (MODE_SOURCE_WORD[source] ?? source);
}

/** 계좌 선택 칩의 키. */
export function accountKey(a: Pick<VenueAccount, 'market' | 'account_id'>): string {
  return `${a.market}|${a.account_id}`;
}


// ─────────────── ui.runtime_paper.v1 · ui.runtime_venue_compare.v1 (DESK2, 요청 때 읽음) ───────────────
//
// 모의 계좌 하나의 execd 모의 venue 상태 · 브로커 현금 · 확인 필요 주문 · 대사 불일치 · 대회 수상 조건, 그리고 같은 시장 Shadow
// 계좌와의 비교. 수치(누계 · 일수 · 종목수 · 횟수 · 진행 bp · 수익률 · 차이)는 전부 서버 값이다 — 이 파일은 읽고 표기만 한다.

export const PAPER_SCHEMA = 'ui.runtime_paper.v1';
export const COMPARE_SCHEMA = 'ui.runtime_venue_compare.v1';

export interface PaperGap {
  field: string;
  reason: string;
}

export interface VenueFile {
  path: string;
  produced_at: string | null;
  producer: string | null;
  age_sec: number | null;
  freshness: string;
  stale_after_sec: number | null;
  freshness_reason: string | null;
}

/** execd `paper_venue_status.json` 의 이 계좌 항목(서버 `venue`). */
export interface VenueBlock {
  status: string;
  declared: boolean;
  state: string | null;
  reason_code: string | null;
  order_capability: boolean | null;
  new_risk_ready: boolean | null;
  degraded: string[] | null;
  manual_intervention: string[] | null;
  universe_generation: number | null;
  notices_connected: boolean | null;
  account_truth: string | null;
  file: VenueFile | null;
  blank_reason: string | null;
}

/** execd 가 러너에 마지막으로 게시한 브로커 현금(서버 `broker_cash`). */
export interface BrokerCash {
  orderable_cash: string | null;
  deposit: string | null;
  currency: string;
  as_of: string | null;
  observed_at: string | null;
  valid_until: string | null;
  quality: string | null;
  source_tr: string | null;
  reason: string | null;
  usable_now: boolean;
  blank_reason: string | null;
}

export interface UnknownOrder {
  source: string;
  order_id: string | null;
  intent_id: string | null;
  instrument_id: string | null;
  symbol: string | null;
  name: string | null;
  side: string | null;
  qty: string | null;
  state: string | null;
  broker_order_id: string | null;
  msg_cd: string | null;
  at: string | null;
  detail: string | null;
}

export interface DivergenceRow {
  reconcile_id: string;
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  order_id: string | null;
  state: string;
  expected: unknown;
  observed: unknown;
  detail: string;
  opened_at: string | null;
}

/** 수상 조건 하나 — 값 · 목표 · 충족 · 진행(bp) · 상태는 서버 값. */
export interface Condition {
  value: string | number | null;
  target: string | number;
  met: boolean | null;
  progress_bp: number | null;
  status: string;
  blank_reason: string | null;
  definition: string;
  definition_uncertain: string | null;
}

export interface TradeAmount extends Condition {
  buy: string | null;
  sell: string | null;
  total: string | null;
}

export interface SymbolCondition extends Condition {
  traded_codes: string[];
  outside_list: string[];
  unresolved: string[];
  /** 대회 종목 목록 — `base_date` = 규정이 고정한 기준일(목록의 as-of, 옛 서버 = null). */
  list: { contest_id: string; base_date: string | null; generation: number; size: number } | null;
}

export interface ReturnInput {
  value: string | null;
  source: string;
  source_note: string;
  /** 예수금 = 브로커 조회 시각, 보유 평가 = 러너 게시 시각. */
  at: string | null;
}

export interface ContestReturn {
  status: string;
  return_pct: string | null;
  return_bp: number | null;
  total_eval: string | null;
  base: string;
  deposit: ReturnInput;
  holdings_value: ReturnInput;
  formula: string;
  definition_uncertain: string | null;
  blank_reason: string | null;
}

export interface Contest {
  contest_id: string;
  window: { first_day: string; last_day: string; from: string | null; until: string | null };
  basis: string;
  fills_in_window: number;
  fills_outside_window: number;
  trade_amount: TradeAmount;
  trading_days: Condition & { dates: string[] };
  symbols: SymbolCondition;
  api_orders: Condition;
  return: ContestReturn;
}

export interface PaperData {
  market: RuntimeMarket;
  account_id: string;
  currency: string;
  venue_kind: string;
  venue_kind_reason: string | null;
  venue: VenueBlock;
  broker_cash: BrokerCash | null;
  broker_cash_blank_reason: string | null;
  unknown_orders: UnknownOrder[] | null;
  unknown_orders_blank_reason: string | null;
  reconcile_divergence: DivergenceRow[] | null;
  reconcile_divergence_blank_reason: string | null;
  contest: Contest | null;
  contest_blank_reason: string | null;
  gaps: PaperGap[];
}

export interface CompareSide {
  account_id: string;
  venue_kind: string;
  currency: string;
  opening: string;
  nav: { value: string | null; status: string | null; published_at: string | null; blank_reason: string | null };
  cash: { value: string; reserved: string; as_of: string | null; blank_reason: string | null };
  holdings_count: number;
  fills_today: { fills: number | null; orders: number | null; blank_reason: string | null };
}

export interface Diff {
  value: string | number | null;
  blank_reason: string | null;
}

export interface HoldingCompare {
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  paper_qty: string | null;
  shadow_qty: string | null;
  presence: string;
  qty_diff: string | null;
}

export interface EntrySide {
  vwap: string | null;
  qty: string;
  fills: number;
  first_at: string | null;
}

export interface EntryCompare {
  scenario_id: string;
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  paper: EntrySide;
  shadow: EntrySide;
  price_diff: string | null;
  price_diff_bp: number | null;
}

export interface CompareData {
  market: RuntimeMarket;
  account_id: string;
  today: string | null;
  paper: CompareSide;
  shadow: CompareSide | null;
  shadow_blank_reason: string | null;
  nav_diff: Diff | null;
  cash_diff: Diff | null;
  holdings: HoldingCompare[] | null;
  fills_today_diff: Diff | null;
  entries: EntryCompare[] | null;
  entries_blank_reason: string | null;
  definition: { diff: string; entries: string; nav: string };
}

const MARKET_CODES = ['KR', 'US'] as const;

function intOf(value: unknown, path: string): number {
  const n = num(value, path);
  if (!Number.isInteger(n)) fail(path, '정수', value);
  return n;
}

function intOrNullOf(value: unknown, path: string): number | null {
  return value === null ? null : intOf(value, path);
}

function boolOf(value: unknown, path: string): boolean {
  const b = boolOrNull(value, path);
  if (b === null) fail(path, '불리언', value);
  return b;
}

function strList(value: unknown, path: string): string[] {
  return list(value, path, (v, p) => str(v, p));
}

function strListOrNull(value: unknown, path: string): string[] | null {
  return value === null ? null : strList(value, path);
}

function parseGapList(value: unknown, path: string): PaperGap[] {
  return list(value, path, (g, p) => {
    const o = obj(g, p);
    return { field: str(has(o, 'field', p), `${p}.field`), reason: str(has(o, 'reason', p), `${p}.reason`) };
  });
}

function parseVenueFile(value: unknown, path: string): VenueFile | null {
  if (value === null) return null;
  const f = obj(value, path);
  return {
    path: str(has(f, 'path', path), `${path}.path`),
    produced_at: timeOrNull(has(f, 'produced_at', path), `${path}.produced_at`),
    producer: strOrNull(has(f, 'producer', path), `${path}.producer`),
    age_sec: intOrNullOf(has(f, 'age_sec', path), `${path}.age_sec`),
    freshness: str(has(f, 'freshness', path), `${path}.freshness`),
    stale_after_sec: intOrNullOf(has(f, 'stale_after_sec', path), `${path}.stale_after_sec`),
    freshness_reason: strOrNull(has(f, 'freshness_reason', path), `${path}.freshness_reason`),
  };
}

function parseVenue(value: unknown, path: string): VenueBlock {
  const o = obj(value, path);
  return {
    status: str(has(o, 'status', path), `${path}.status`),
    declared: boolOf(has(o, 'declared', path), `${path}.declared`),
    state: strOrNull(has(o, 'state', path), `${path}.state`),
    reason_code: strOrNull(has(o, 'reason_code', path), `${path}.reason_code`),
    order_capability: boolOrNull(has(o, 'order_capability', path), `${path}.order_capability`),
    new_risk_ready: boolOrNull(has(o, 'new_risk_ready', path), `${path}.new_risk_ready`),
    degraded: strListOrNull(has(o, 'degraded', path), `${path}.degraded`),
    manual_intervention: strListOrNull(has(o, 'manual_intervention', path), `${path}.manual_intervention`),
    universe_generation: intOrNullOf(has(o, 'universe_generation', path), `${path}.universe_generation`),
    notices_connected: boolOrNull(has(o, 'notices_connected', path), `${path}.notices_connected`),
    account_truth: strOrNull(has(o, 'account_truth', path), `${path}.account_truth`),
    file: parseVenueFile(has(o, 'file', path), `${path}.file`),
    blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
  };
}

/** `broker_cash`(execd 가 러너에 게시한 브로커 현금) — 모의 · 실거래 모델이 같은 모양(서버 `broker_cash_of`). */
export function parseBrokerCash(value: unknown, path: string): BrokerCash | null {
  if (value === null) return null;
  const o = obj(value, path);
  return {
    orderable_cash: decimalOrNull(has(o, 'orderable_cash', path), `${path}.orderable_cash`),
    deposit: decimalOrNull(has(o, 'deposit', path), `${path}.deposit`),
    currency: str(has(o, 'currency', path), `${path}.currency`),
    as_of: timeOrNull(has(o, 'as_of', path), `${path}.as_of`),
    observed_at: timeOrNull(has(o, 'observed_at', path), `${path}.observed_at`),
    valid_until: timeOrNull(has(o, 'valid_until', path), `${path}.valid_until`),
    quality: strOrNull(has(o, 'quality', path), `${path}.quality`),
    source_tr: strOrNull(has(o, 'source_tr', path), `${path}.source_tr`),
    reason: strOrNull(has(o, 'reason', path), `${path}.reason`),
    usable_now: boolOf(has(o, 'usable_now', path), `${path}.usable_now`),
    blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
  };
}

function parseUnknown(value: unknown, path: string): UnknownOrder {
  const o = obj(value, path);
  const s = (k: string) => strOrNull(has(o, k, path), `${path}.${k}`);
  return {
    source: str(has(o, 'source', path), `${path}.source`),
    order_id: s('order_id'),
    intent_id: s('intent_id'),
    instrument_id: s('instrument_id'),
    symbol: s('symbol'),
    name: s('name'),
    side: s('side'),
    qty: decimalOrNull(has(o, 'qty', path), `${path}.qty`),
    state: s('state'),
    broker_order_id: s('broker_order_id'),
    msg_cd: s('msg_cd'),
    at: timeOrNull(has(o, 'at', path), `${path}.at`),
    detail: s('detail'),
  };
}

export function parseDivergence(value: unknown, path: string): DivergenceRow {
  const o = obj(value, path);
  return {
    reconcile_id: str(has(o, 'reconcile_id', path), `${path}.reconcile_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    order_id: strOrNull(has(o, 'order_id', path), `${path}.order_id`),
    state: str(has(o, 'state', path), `${path}.state`),
    expected: has(o, 'expected', path),
    observed: has(o, 'observed', path),
    detail: str(has(o, 'detail', path), `${path}.detail`),
    opened_at: timeOrNull(has(o, 'opened_at', path), `${path}.opened_at`),
  };
}

/** 조건 값 — 금액은 10진 문자열, 개수는 정수, 없으면 null. */
function conditionValue(value: unknown, path: string): string | number | null {
  if (value === null) return null;
  return typeof value === 'string' ? decimal(value, path) : intOf(value, path);
}

function parseCondition(o: Obj, path: string): Condition {
  const target = conditionValue(has(o, 'target', path), `${path}.target`);
  if (target === null) fail(`${path}.target`, '목표값', null);
  return {
    value: conditionValue(has(o, 'value', path), `${path}.value`),
    target,
    met: boolOrNull(has(o, 'met', path), `${path}.met`),
    progress_bp: intOrNullOf(has(o, 'progress_bp', path), `${path}.progress_bp`),
    status: str(has(o, 'status', path), `${path}.status`),
    blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
    definition: str(has(o, 'definition', path), `${path}.definition`),
    definition_uncertain: strOrNull(opt(o, 'definition_uncertain'), `${path}.definition_uncertain`),
  };
}

function parseReturnInput(o: Obj, path: string, atKey: string): ReturnInput {
  return {
    value: decimalOrNull(has(o, 'value', path), `${path}.value`),
    source: str(has(o, 'source', path), `${path}.source`),
    source_note: str(has(o, 'source_note', path), `${path}.source_note`),
    at: timeOrNull(has(o, atKey, path), `${path}.${atKey}`),
  };
}

function parseReturn(value: unknown, path: string): ContestReturn {
  const r = obj(value, path);
  const ip = `${path}.inputs`;
  const inputs = obj(has(r, 'inputs', path), ip);
  return {
    status: str(has(r, 'status', path), `${path}.status`),
    return_pct: decimalOrNull(has(r, 'return_pct', path), `${path}.return_pct`),
    return_bp: intOrNullOf(has(r, 'return_bp', path), `${path}.return_bp`),
    total_eval: decimalOrNull(has(r, 'total_eval', path), `${path}.total_eval`),
    base: decimal(has(r, 'base', path), `${path}.base`),
    deposit: parseReturnInput(obj(has(inputs, 'deposit', ip), `${ip}.deposit`), `${ip}.deposit`, 'as_of'),
    holdings_value: parseReturnInput(obj(has(inputs, 'holdings_value', ip), `${ip}.holdings_value`), `${ip}.holdings_value`, 'published_at'),
    formula: str(has(r, 'formula', path), `${path}.formula`),
    definition_uncertain: strOrNull(has(r, 'definition_uncertain', path), `${path}.definition_uncertain`),
    blank_reason: strOrNull(has(r, 'blank_reason', path), `${path}.blank_reason`),
  };
}

function parseSymbolList(value: unknown, path: string): SymbolCondition['list'] {
  if (value === null) return null;
  const l = obj(value, path);
  return {
    contest_id: str(has(l, 'contest_id', path), `${path}.contest_id`),
    base_date: strOrNull(opt(l, 'base_date') ?? null, `${path}.base_date`),
    generation: intOf(has(l, 'generation', path), `${path}.generation`),
    size: intOf(has(l, 'size', path), `${path}.size`),
  };
}

function parseContest(value: unknown, path: string): Contest | null {
  if (value === null) return null;
  const o = obj(value, path);
  const wp = `${path}.window`;
  const w = obj(has(o, 'window', path), wp);
  const ap = `${path}.trade_amount`;
  const a = obj(has(o, 'trade_amount', path), ap);
  const dp = `${path}.trading_days`;
  const d = obj(has(o, 'trading_days', path), dp);
  const sp = `${path}.symbols`;
  const sy = obj(has(o, 'symbols', path), sp);
  const op = `${path}.api_orders`;
  return {
    contest_id: str(has(o, 'contest_id', path), `${path}.contest_id`),
    window: {
      first_day: str(has(w, 'first_day', wp), `${wp}.first_day`),
      last_day: str(has(w, 'last_day', wp), `${wp}.last_day`),
      from: timeOrNull(has(w, 'from', wp), `${wp}.from`),
      until: timeOrNull(has(w, 'until', wp), `${wp}.until`),
    },
    basis: str(has(o, 'basis', path), `${path}.basis`),
    fills_in_window: intOf(has(o, 'fills_in_window', path), `${path}.fills_in_window`),
    fills_outside_window: intOf(has(o, 'fills_outside_window', path), `${path}.fills_outside_window`),
    trade_amount: {
      ...parseCondition(a, ap),
      buy: decimalOrNull(has(a, 'buy', ap), `${ap}.buy`),
      sell: decimalOrNull(has(a, 'sell', ap), `${ap}.sell`),
      total: decimalOrNull(has(a, 'total', ap), `${ap}.total`),
    },
    trading_days: { ...parseCondition(d, dp), dates: strList(has(d, 'dates', dp), `${dp}.dates`) },
    symbols: {
      ...parseCondition(sy, sp),
      traded_codes: strList(has(sy, 'traded_codes', sp), `${sp}.traded_codes`),
      outside_list: strList(has(sy, 'outside_list', sp), `${sp}.outside_list`),
      unresolved: strList(has(sy, 'unresolved', sp), `${sp}.unresolved`),
      list: parseSymbolList(has(sy, 'list', sp), `${sp}.list`),
    },
    api_orders: parseCondition(obj(has(o, 'api_orders', path), op), op),
    return: parseReturn(has(o, 'return', path), `${path}.return`),
  };
}

function parsePaperData(value: unknown, path: string): PaperData {
  const o = obj(value, path);
  const unknown = has(o, 'unknown_orders', path);
  const divergence = has(o, 'reconcile_divergence', path);
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, MARKET_CODES),
    account_id: str(has(o, 'account_id', path), `${path}.account_id`),
    currency: str(has(o, 'currency', path), `${path}.currency`),
    venue_kind: str(has(o, 'venue_kind', path), `${path}.venue_kind`),
    venue_kind_reason: strOrNull(has(o, 'venue_kind_reason', path), `${path}.venue_kind_reason`),
    venue: parseVenue(has(o, 'venue', path), `${path}.venue`),
    broker_cash: parseBrokerCash(has(o, 'broker_cash', path), `${path}.broker_cash`),
    broker_cash_blank_reason: strOrNull(has(o, 'broker_cash_blank_reason', path), `${path}.broker_cash_blank_reason`),
    unknown_orders: unknown === null ? null : list(unknown, `${path}.unknown_orders`, parseUnknown),
    unknown_orders_blank_reason: strOrNull(has(o, 'unknown_orders_blank_reason', path), `${path}.unknown_orders_blank_reason`),
    reconcile_divergence: divergence === null ? null : list(divergence, `${path}.reconcile_divergence`, parseDivergence),
    reconcile_divergence_blank_reason: strOrNull(has(o, 'reconcile_divergence_blank_reason', path), `${path}.reconcile_divergence_blank_reason`),
    contest: parseContest(has(o, 'contest', path), `${path}.contest`),
    contest_blank_reason: strOrNull(has(o, 'contest_blank_reason', path), `${path}.contest_blank_reason`),
    gaps: parseGapList(has(o, 'gaps', path), `${path}.gaps`),
  };
}

export type PaperEnvelope = Envelope<typeof PAPER_SCHEMA, PaperData>;

export function parsePaperModel(raw: unknown): PaperEnvelope {
  return parseEnvelope(raw, PAPER_SCHEMA, parsePaperData);
}

function parseSide(value: unknown, path: string): CompareSide {
  const o = obj(value, path);
  const np = `${path}.nav`;
  const nav = obj(has(o, 'nav', path), np);
  const cp = `${path}.cash`;
  const cash = obj(has(o, 'cash', path), cp);
  const fp = `${path}.fills_today`;
  const ft = obj(has(o, 'fills_today', path), fp);
  return {
    account_id: str(has(o, 'account_id', path), `${path}.account_id`),
    venue_kind: str(has(o, 'venue_kind', path), `${path}.venue_kind`),
    currency: str(has(o, 'currency', path), `${path}.currency`),
    opening: decimal(has(o, 'opening', path), `${path}.opening`),
    nav: {
      value: decimalOrNull(has(nav, 'value', np), `${np}.value`),
      status: strOrNull(has(nav, 'status', np), `${np}.status`),
      published_at: timeOrNull(has(nav, 'published_at', np), `${np}.published_at`),
      blank_reason: strOrNull(has(nav, 'blank_reason', np), `${np}.blank_reason`),
    },
    cash: {
      value: decimal(has(cash, 'value', cp), `${cp}.value`),
      reserved: decimal(has(cash, 'reserved', cp), `${cp}.reserved`),
      as_of: timeOrNull(has(cash, 'as_of', cp), `${cp}.as_of`),
      blank_reason: strOrNull(has(cash, 'blank_reason', cp), `${cp}.blank_reason`),
    },
    holdings_count: intOf(has(o, 'holdings_count', path), `${path}.holdings_count`),
    fills_today: {
      fills: intOrNullOf(has(ft, 'fills', fp), `${fp}.fills`),
      orders: intOrNullOf(has(ft, 'orders', fp), `${fp}.orders`),
      blank_reason: strOrNull(has(ft, 'blank_reason', fp), `${fp}.blank_reason`),
    },
  };
}

function parseDiff(value: unknown, path: string): Diff | null {
  if (value === null) return null;
  const o = obj(value, path);
  return {
    value: conditionValue(has(o, 'value', path), `${path}.value`),
    blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
  };
}

function parseEntrySide(value: unknown, path: string): EntrySide {
  const o = obj(value, path);
  return {
    vwap: decimalOrNull(has(o, 'vwap', path), `${path}.vwap`),
    qty: decimal(has(o, 'qty', path), `${path}.qty`),
    fills: intOf(has(o, 'fills', path), `${path}.fills`),
    first_at: timeOrNull(has(o, 'first_at', path), `${path}.first_at`),
  };
}

function parseHoldingCompare(value: unknown, path: string): HoldingCompare {
  const o = obj(value, path);
  return {
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    paper_qty: decimalOrNull(has(o, 'paper_qty', path), `${path}.paper_qty`),
    shadow_qty: decimalOrNull(has(o, 'shadow_qty', path), `${path}.shadow_qty`),
    presence: str(has(o, 'presence', path), `${path}.presence`),
    qty_diff: decimalOrNull(has(o, 'qty_diff', path), `${path}.qty_diff`),
  };
}

function parseEntryCompare(value: unknown, path: string): EntryCompare {
  const o = obj(value, path);
  return {
    scenario_id: str(has(o, 'scenario_id', path), `${path}.scenario_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    paper: parseEntrySide(has(o, 'paper', path), `${path}.paper`),
    shadow: parseEntrySide(has(o, 'shadow', path), `${path}.shadow`),
    price_diff: decimalOrNull(has(o, 'price_diff', path), `${path}.price_diff`),
    price_diff_bp: intOrNullOf(has(o, 'price_diff_bp', path), `${path}.price_diff_bp`),
  };
}

function parseCompareData(value: unknown, path: string): CompareData {
  const o = obj(value, path);
  const shadow = has(o, 'shadow', path);
  const holdings = has(o, 'holdings', path);
  const entries = has(o, 'entries', path);
  const dp = `${path}.definition`;
  const def = obj(has(o, 'definition', path), dp);
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, MARKET_CODES),
    account_id: str(has(o, 'account_id', path), `${path}.account_id`),
    today: strOrNull(has(o, 'today', path), `${path}.today`),
    paper: parseSide(has(o, 'paper', path), `${path}.paper`),
    shadow: shadow === null ? null : parseSide(shadow, `${path}.shadow`),
    shadow_blank_reason: strOrNull(has(o, 'shadow_blank_reason', path), `${path}.shadow_blank_reason`),
    nav_diff: parseDiff(has(o, 'nav_diff', path), `${path}.nav_diff`),
    cash_diff: parseDiff(has(o, 'cash_diff', path), `${path}.cash_diff`),
    holdings: holdings === null ? null : list(holdings, `${path}.holdings`, parseHoldingCompare),
    fills_today_diff: parseDiff(has(o, 'fills_today_diff', path), `${path}.fills_today_diff`),
    entries: entries === null ? null : list(entries, `${path}.entries`, parseEntryCompare),
    entries_blank_reason: strOrNull(has(o, 'entries_blank_reason', path), `${path}.entries_blank_reason`),
    definition: {
      diff: str(has(def, 'diff', dp), `${dp}.diff`),
      entries: str(has(def, 'entries', dp), `${dp}.entries`),
      nav: str(has(def, 'nav', dp), `${dp}.nav`),
    },
  };
}

export type CompareEnvelope = Envelope<typeof COMPARE_SCHEMA, CompareData>;

export function parseCompareModel(raw: unknown): CompareEnvelope {
  return parseEnvelope(raw, COMPARE_SCHEMA, parseCompareData);
}

/** `ui.runtime_paper.v1` 주소(계좌 필수). */
export function paperPath(market: RuntimeMarket, account: string): string {
  return `/api/v1/runtime/paper?${new URLSearchParams({ market, account })}`;
}

/** `ui.runtime_venue_compare.v1` 주소(모의 계좌 필수). */
export function comparePath(market: RuntimeMarket, account: string): string {
  return `/api/v1/runtime/venue-compare?${new URLSearchParams({ market, account })}`;
}

/** 수상 조건 네 줄 — 이름과 서버 몫의 순서(배치만). */
export const CONDITION_ROWS = [
  { key: 'trade_amount', label: '매매금액 누계', unit: 'money' },
  { key: 'trading_days', label: '매매일수', unit: '일' },
  { key: 'symbols', label: '매매종목수', unit: '종목' },
  { key: 'api_orders', label: 'Open API 체결 횟수', unit: '회' },
] as const;

export type ConditionKey = (typeof CONDITION_ROWS)[number]['key'];

/** 조건 값 · 목표 표기 — 금액은 원, 개수는 단위. 값이 없으면 null(화면은 사유를 그린다). */
export function conditionText(c: Condition, unit: string, currency: string): { value: string | null; target: string } {
  const show = (v: string | number) => (unit === 'money' ? moneyText(String(v), currency) : `${typeof v === 'string' ? decimalText(v) : v}${unit}`);
  return { value: c.value === null ? null : show(c.value), target: show(c.target) };
}

/** 부호 붙은 차이 표기(서버 차이 값 그대로, 양수에 + 만 붙인다). */
export function signedText(value: string | number | null, currency: string | null = null): string | null {
  if (value === null) return null;
  const text = String(value);
  const plus = !text.startsWith('-') && /[1-9]/.test(text) ? '+' : '';
  return currency === null ? `${plus}${decimalText(text)}` : `${plus}${moneyText(text, currency)}`;
}

// ─────────────── ui.runtime_paper_accounts.v1 (요청 때 읽음, 계좌 선택 없음) ───────────────
//
// 러너의 모의 계좌 상태 파일(`paper_account_status.json`) 투영 — 계좌마다 러너 편입(OPEN) · 제외(EXCLUDED)와 그 사유 코드 · 문장, 장부 개설
// 기록, 대회 목록 종목 수, 배포 설정의 선언 여부, 그리고 그 파일을 지금 러너 프로세스가 썼는지(서버 판정). 선언도 기록도 없으면 서버가
// NOT_DECLARED + 사유를 싣는다 — 화면은 그 줄만 그리고, 없는 값을 채우지 않는다.

export const PAPER_ACCOUNTS_SCHEMA = 'ui.runtime_paper_accounts.v1';

/** 배포 하나의 러너 상태 파일(서버 `files[]`, 계좌 행의 `file`). */
export interface RunnerFile extends VenueFile {
  status: string;
  accounts: number | null;
  blank_reason: string | null;
}

/** 러너가 장부를 연 근거(서버 `opening` — 개설 현금은 10진 문자열, 시각은 ISO). */
export interface RunnerOpening {
  opening_cash: string | null;
  venue: string | null;
  deposit_source_tr: string | null;
  deposit_as_of: string | null;
  held_instruments: number | null;
  cash_source_tr: string | null;
  cash_as_of: string | null;
  observed_at: string | null;
  opened_at: string | null;
  config_sha256: string | null;
}

/** 계좌 한 줄 — 러너 기록(REPORTED) 또는 선언됐으나 기록 없음(NOT_REPORTED · UNREADABLE). */
export interface RunnerAccount {
  account_id: string;
  market: string | null;
  declared: boolean;
  contest: string | null;
  status: string;
  execution_mode: string | null;
  state: string | null;
  reason_code: string | null;
  detail: string | null;
  opening: RunnerOpening | null;
  tradable_instruments: number | null;
  tradable_not_ready: string | null;
  file: RunnerFile | null;
  blank_reason: string | null;
}

export interface PaperAccountsData {
  status: string;
  blank_reason: string | null;
  accounts: RunnerAccount[];
  files: RunnerFile[];
  gaps: PaperGap[];
}

function parseRunnerFile(value: unknown, path: string): RunnerFile {
  const base = parseVenueFile(value, path);
  if (base === null) fail(path, '러너 상태 파일 객체', value);
  const f = obj(value, path);
  return {
    ...base,
    status: str(has(f, 'status', path), `${path}.status`),
    accounts: intOrNullOf(has(f, 'accounts', path), `${path}.accounts`),
    blank_reason: strOrNull(has(f, 'blank_reason', path), `${path}.blank_reason`),
  };
}

function parseRunnerOpening(value: unknown, path: string): RunnerOpening | null {
  if (value === null) return null;
  const o = obj(value, path);
  const s = (k: string) => strOrNull(has(o, k, path), `${path}.${k}`);
  const t = (k: string) => timeOrNull(has(o, k, path), `${path}.${k}`);
  return {
    opening_cash: decimalOrNull(has(o, 'opening_cash', path), `${path}.opening_cash`),
    venue: s('venue'),
    deposit_source_tr: s('deposit_source_tr'),
    deposit_as_of: t('deposit_as_of'),
    held_instruments: intOrNullOf(has(o, 'held_instruments', path), `${path}.held_instruments`),
    cash_source_tr: s('cash_source_tr'),
    cash_as_of: t('cash_as_of'),
    observed_at: t('observed_at'),
    opened_at: t('opened_at'),
    config_sha256: s('config_sha256'),
  };
}

function parseRunnerAccount(value: unknown, path: string): RunnerAccount {
  const o = obj(value, path);
  const s = (k: string) => strOrNull(has(o, k, path), `${path}.${k}`);
  const file = has(o, 'file', path);
  return {
    account_id: str(has(o, 'account_id', path), `${path}.account_id`),
    market: s('market'),
    declared: boolOf(has(o, 'declared', path), `${path}.declared`),
    contest: s('contest'),
    status: str(has(o, 'status', path), `${path}.status`),
    execution_mode: s('execution_mode'),
    state: s('state'),
    reason_code: s('reason_code'),
    detail: s('detail'),
    opening: parseRunnerOpening(has(o, 'opening', path), `${path}.opening`),
    tradable_instruments: intOrNullOf(has(o, 'tradable_instruments', path), `${path}.tradable_instruments`),
    tradable_not_ready: s('tradable_not_ready'),
    file: file === null ? null : parseRunnerFile(file, `${path}.file`),
    blank_reason: s('blank_reason'),
  };
}

function parsePaperAccountsData(value: unknown, path: string): PaperAccountsData {
  const o = obj(value, path);
  return {
    status: str(has(o, 'status', path), `${path}.status`),
    blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
    accounts: list(has(o, 'accounts', path), `${path}.accounts`, parseRunnerAccount),
    files: list(has(o, 'files', path), `${path}.files`, parseRunnerFile),
    gaps: parseGapList(has(o, 'gaps', path), `${path}.gaps`),
  };
}

export type PaperAccountsEnvelope = Envelope<typeof PAPER_ACCOUNTS_SCHEMA, PaperAccountsData>;

export function parsePaperAccountsModel(raw: unknown): PaperAccountsEnvelope {
  return parseEnvelope(raw, PAPER_ACCOUNTS_SCHEMA, parsePaperAccountsData);
}

/** `ui.runtime_paper_accounts.v1` 주소(인자 없음 — 모든 배포의 모의 계좌). */
export function paperAccountsPath(): string {
  return '/api/v1/runtime/paper-accounts';
}

/** 고른 계좌의 러너 줄 — 계좌 ID 가 같고 시장이 같거나 서버가 시장을 싣지 못한 줄. */
export function runnerRow(data: PaperAccountsData | null, account: Pick<VenueAccount, 'market' | 'account_id'>): RunnerAccount | null {
  return data?.accounts.find((r) => r.account_id === account.account_id && (r.market === null || r.market === account.market)) ?? null;
}

/** 계좌 목록이 KIS 모의투자로 싣지 않은 러너 · 선언 계좌 — 데스크와 자동매매가 어긋나는 자리라 숨기지 않는다. */
export function unlistedRunnerAccounts(data: PaperAccountsData | null, paper: readonly VenueAccount[]): RunnerAccount[] {
  return (data?.accounts ?? []).filter((r) => !paper.some((a) => a.account_id === r.account_id && (r.market === null || r.market === a.market)));
}
