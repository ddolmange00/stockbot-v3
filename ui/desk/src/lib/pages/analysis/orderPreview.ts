/**
 * 주문 미리보기(STAGE-BOUNDARIES §9-6 O2 · DESK-1018 §3.1 · §4.1 C1) — `ui.order_preview.v2`(`/api/v1/instrument/order-preview`).
 * v2(T2.6, 정민님 2026-10-18 결정 8) = 지정가만: 응답의 `order_type` 은 늘 `LIMIT`, v1 의 `market_ceiling` 은 없어지고 매수는
 * `chase_limit`(예전 시장가 매수가 나가던 최대 체결가 — 창이 지정가로 고를 수 있는 값)으로 바뀌었다. 이 가드는 v1 을 받지 않는다.
 *
 * 호가 단위 · 가격 제한폭 · 한 번 체결의 수수료 · 증권사 주문가능 현금 · 토스 한도 · 추격 상한 · 수량(`sizing`)은 서버가 러너 ·
 * 사전 검사 · 주문 문(door)과 같은 함수로 낸 값이다. 화면은 수량 · 수수료 · 필요 현금 · 호가 거리 · 확인 문턱을 계산하지 않고
 * 그대로 적는다(주 수는 서버가 정수로 내림, 확인 문턱 3 % · 10틱은 서버 상수 [U]).
 */
import { boolOrNull, fail, has, list, num, numOrNull, obj, oneOf, oneOfOrNull, opt, parseEnvelope, str, strOrNull, type Envelope, type Obj } from '../../data/guard';
import { decimal, decimalOrNull } from '../../data/runtime';
import { parseBrokerCash, type BrokerCash } from '../auto/paper';

export const ORDER_PREVIEW_SCHEMA = 'ui.order_preview.v2';

/**
 * 수량을 묻는 기준(`qty_basis`). `RISK_R`(f67950068)은 미리보기에만 — 서버 주문 문은 받지 않으므로 창은 미리보기가 정한 주 수를
 * `SHARES` 로 보낸다(`DOOR_BASES`).
 */
export const QTY_BASES = ['SHARES', 'AMOUNT', 'CASH_PCT', 'RISK_R'] as const;
export type QtyBasis = (typeof QTY_BASES)[number];
/** 서버 주문 문이 받는 기준. */
export const DOOR_BASES = ['SHARES', 'AMOUNT', 'CASH_PCT'] as const;
export type DoorBasis = (typeof DOOR_BASES)[number];

/** R 배수의 상한(bp, 10 R — 서버 `R_BP_MAX`). */
export const R_BP_MAX = 100000;

/** 1R 비율 블록(서버 `symbol_plan::risk_rate_json`) — 창이 쓰는 칸만. 기준 이름(`basis_label`)은 진입의 실제 위험이 아님을 말한다. */
export interface RiskRate {
  policy_id: string | null;
  policy_kind: string | null;
  policy_name: string | null;
  rate_ppm: number | null;
  rate_bp: number | null;
  basis_label: string | null;
  basis_text: string | null;
}

/** R 기준 수량의 근거(`sizing.risk_r`, RISK_R 일 때만) — 값마다 없으면 그 사유. */
export interface RiskR {
  r_bp: number;
  /** R 배수 글(`5000` → `0.5`) — 서버 글 그대로. */
  r_multiple: string;
  /** 1R = NAV × 사람 주문 패키지 비율(등급 단계 · 섹터 역할 미적용 — 서버가 false 로 말함). */
  r_unit: RiskUnitCell | null;
  r_unit_blank_reason: string | null;
  /** 러너가 게시한 계좌 자본 기준 — 유효 기간이 없어 게시 시각(`as_of`)을 그대로 보인다. */
  nav: RiskNav | null;
  nav_blank_reason: string | null;
  stop_line: string | null;
  stop_line_blank_reason: string | null;
  /** 손절의 출처 — `STOP_LINE`(신규 진입의 손절선) · `LOT_STRUCTURAL_STOP`(추가 매수 로트의 지금 손절). */
  stop_source: string | null;
  /** 손실에 든 매수 · 매도 수수료 · 세금(`fee_in_loss: true`). */
  fees: { entry: string; exit: string } | null;
  /** 지정가 − 손절선(1주당 손실). */
  stop_distance: string | null;
  stop_distance_blank_reason: string | null;
  /** R × 1R — 손절까지 허용 손실. */
  loss_budget: string | null;
  loss_budget_blank_reason: string | null;
  /** 정한 주 수의 손절까지 손실(수수료 · 세금 미포함 — `fee_in_loss: false`). */
  loss_at_stop: string | null;
  loss_at_stop_blank_reason: string | null;
  loss_at_stop_r_bp: number | null;
  loss_at_stop_nav_bp: number | null;
  fee_in_loss: boolean;
  formula: string;
}

/** 1R(서버 `unit_cells` r_unit) — NAV × 사람 주문 패키지 비율(등급 단계 · 섹터 역할 미적용). */
export interface RiskUnitCell {
  amount: string;
  currency: string;
  package: string;
  rate: RiskRate;
  grade_step_applied: boolean;
  sector_role_applied: boolean;
}

/** 1R 의 분모 NAV(서버 `unit_cells` nav) — 러너 게시 자본 기준, 게시 나이(`age_ms`)와 규칙(`stale_after_ms`) 넘김(`stale`). */
export interface RiskNav {
  amount: string;
  currency: string;
  source: string;
  basis: string | null;
  as_of: string | null;
  at_cost: number;
  age_ms: number | null;
  stale: boolean;
  stale_after_ms: number | null;
}

function parseUnit(value: unknown, up: string): RiskUnitCell | null {
  if (value === null || value === undefined) return null;
  const u = obj(value, up);
  const r = obj(has(u, 'rate', up), `${up}.rate`);
  const rp = `${up}.rate`;
  return {
    amount: decimal(has(u, 'amount', up), `${up}.amount`),
    currency: str(has(u, 'currency', up), `${up}.currency`),
    package: str(has(u, 'package', up), `${up}.package`),
    rate: {
      policy_id: strOrNull(opt(r, 'policy_id'), `${rp}.policy_id`),
      policy_kind: strOrNull(opt(r, 'policy_kind'), `${rp}.policy_kind`),
      policy_name: strOrNull(opt(r, 'policy_name'), `${rp}.policy_name`),
      rate_ppm: numOrNull(opt(r, 'rate_ppm'), `${rp}.rate_ppm`),
      rate_bp: numOrNull(opt(r, 'rate_bp'), `${rp}.rate_bp`),
      basis_label: strOrNull(opt(r, 'basis_label'), `${rp}.basis_label`),
      basis_text: strOrNull(opt(r, 'basis_text'), `${rp}.basis_text`),
    },
    grade_step_applied: boolOrNull(has(u, 'grade_step_applied', up), `${up}.grade_step_applied`) === true,
    sector_role_applied: boolOrNull(has(u, 'sector_role_applied', up), `${up}.sector_role_applied`) === true,
  };
}

function parseNav(value: unknown, np: string): RiskNav | null {
  if (value === null || value === undefined) return null;
  const n = obj(value, np);
  return {
    amount: decimal(has(n, 'amount', np), `${np}.amount`),
    currency: str(has(n, 'currency', np), `${np}.currency`),
    source: str(has(n, 'source', np), `${np}.source`),
    basis: strOrNull(has(n, 'basis', np), `${np}.basis`),
    as_of: strOrNull(has(n, 'as_of', np), `${np}.as_of`),
    at_cost: num(has(n, 'at_cost', np), `${np}.at_cost`),
    age_ms: numOrNull(opt(n, 'age_ms'), `${np}.age_ms`),
    stale: opt(n, 'stale') === true,
    stale_after_ms: numOrNull(opt(n, 'stale_after_ms'), `${np}.stale_after_ms`),
  };
}

function parseFees(value: unknown, path: string): { entry: string; exit: string } | null {
  if (value === null || value === undefined) return null;
  const f = obj(value, path);
  return { entry: decimal(has(f, 'entry', path), `${path}.entry`), exit: decimal(has(f, 'exit', path), `${path}.exit`) };
}

function parseRisk(value: unknown, path: string): RiskBlock | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const stop = has(o, 'stop', path);
  const fee = has(o, 'fee_in_loss', path);
  if (typeof fee !== 'boolean') fail(`${path}.fee_in_loss`, '불리언', fee);
  const scope = opt(o, 'scope');
  return {
    scope: scope === null ? null : oneOf(scope, `${path}.scope`, RISK_SCOPES),
    lot: parseRiskLot(opt(o, 'lot'), `${path}.lot`),
    lot_blank_reason: why(o, 'lot', path),
    stop:
      stop === null
        ? null
        : (() => {
            const so = obj(stop, `${path}.stop`);
            const sp = `${path}.stop`;
            return {
              price: decimal(has(so, 'price', sp), `${sp}.price`),
              source: str(has(so, 'source', sp), `${sp}.source`),
              position_id: strOrNull(has(so, 'position_id', sp), `${sp}.position_id`),
            };
          })(),
    stop_blank_reason: why(o, 'stop', path),
    qty: decimalOrNull(has(o, 'qty', path), `${path}.qty`),
    qty_source: strOrNull(has(o, 'qty_source', path), `${path}.qty_source`),
    qty_blank_reason: why(o, 'qty', path),
    stop_distance: decimalOrNull(has(o, 'stop_distance', path), `${path}.stop_distance`),
    stop_distance_blank_reason: why(o, 'stop_distance', path),
    loss_at_stop: decimalOrNull(has(o, 'loss_at_stop', path), `${path}.loss_at_stop`),
    loss_at_stop_blank_reason: why(o, 'loss_at_stop', path),
    fees: parseFees(has(o, 'fees', path), `${path}.fees`),
    fee_in_loss: fee,
    currency: str(has(o, 'currency', path), `${path}.currency`),
    loss_at_stop_nav_bp: numOrNull(has(o, 'loss_at_stop_nav_bp', path), `${path}.loss_at_stop_nav_bp`),
    loss_at_stop_r_bp: numOrNull(has(o, 'loss_at_stop_r_bp', path), `${path}.loss_at_stop_r_bp`),
    loss_at_stop_r: strOrNull(has(o, 'loss_at_stop_r', path), `${path}.loss_at_stop_r`),
    loss_at_stop_r_blank_reason: why(o, 'loss_at_stop_r', path),
    nav: parseNav(has(o, 'nav', path), `${path}.nav`),
    nav_blank_reason: why(o, 'nav', path),
    r_unit: parseUnit(has(o, 'r_unit', path), `${path}.r_unit`),
    r_unit_blank_reason: why(o, 'r_unit', path),
    stale: opt(o, 'stale') === true,
    stale_cause: causeText(opt(o, 'stale_cause'), `${path}.stale_cause`),
    formula: strOrNull(opt(o, 'formula'), `${path}.formula`),
    lines: parseRiskLines(opt(o, 'lines'), `${path}.lines`),
  };
}

function parseDefaultPrice(value: unknown, path: string): DefaultPrice | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return {
    price: decimal(has(o, 'price', path), `${path}.price`),
    side: oneOf(has(o, 'side', path), `${path}.side`, ['ASK', 'BID'] as const),
    basis: oneOf(has(o, 'basis', path), `${path}.basis`, ['BEST_ASK', 'BEST_BID'] as const),
    source: str(has(o, 'source', path), `${path}.source`),
    observed_at: strOrNull(has(o, 'observed_at', path), `${path}.observed_at`),
    age_ms: num(has(o, 'age_ms', path), `${path}.age_ms`),
    text: str(has(o, 'text', path), `${path}.text`),
  };
}

/** 슬라이더 눈금(bp) — 서버 `sizing.steps` 가 없을 때(가용을 못 읽음) 눈금 자리만 그리는 값. 서버 `STEPS_BP` 와 같은 넷. */
export const STEP_MARKS_BP = [1000, 2500, 5000, 10000] as const;

export interface PreviewTick {
  size: string;
  aligned: boolean;
  /** 이 가격을 내림 · 올림한 호가 단위의 가격(서버 호가 단위 표). */
  down: string;
  up: string;
  /** 한 칸 아래 · 위의 호가 단위 가격(5be401b54 — 구간 경계도 서버가 바르게) — 가장 낮은 호가면 prev 는 null 과 그 사유. */
  prev: string | null;
  prev_blank_reason: string | null;
  next: string | null;
  next_blank_reason: string | null;
}

/** 지정가 기본값(서버 `default_price`) — 바로 체결되는 쪽의 최우선 호가와 그 원천 · 시각 · 나이. */
export interface DefaultPrice {
  price: string;
  side: 'ASK' | 'BID';
  basis: 'BEST_ASK' | 'BEST_BID';
  source: string;
  observed_at: string | null;
  age_ms: number;
  text: string;
}

/** `risk.scope` 값. */
export const RISK_SCOPES = ['ORDER', 'LOT_AFTER_ADD'] as const;

/** `risk.lot` — 서버 값 그대로(빈 칸마다 그 사유). */
export interface RiskLot {
  position_id: string;
  held_qty: string;
  held_cost: string;
  held_avg_price: string;
  held_entry_fee: string | null;
  held_entry_fee_blank_reason: string | null;
  add_qty: string | null;
  add_qty_blank_reason: string | null;
  add_entry_fee: string | null;
  add_entry_fee_blank_reason: string | null;
  qty_after: string | null;
  qty_after_blank_reason: string | null;
}

function parseRiskLot(value: unknown, path: string): RiskLot | null {
  if (value === null) return null;
  const o = obj(value, path);
  return {
    position_id: str(has(o, 'position_id', path), `${path}.position_id`),
    held_qty: decimal(has(o, 'held_qty', path), `${path}.held_qty`),
    held_cost: decimal(has(o, 'held_cost', path), `${path}.held_cost`),
    held_avg_price: decimal(has(o, 'held_avg_price', path), `${path}.held_avg_price`),
    held_entry_fee: decimalOrNull(has(o, 'held_entry_fee', path), `${path}.held_entry_fee`),
    held_entry_fee_blank_reason: why(o, 'held_entry_fee', path),
    add_qty: decimalOrNull(has(o, 'add_qty', path), `${path}.add_qty`),
    add_qty_blank_reason: why(o, 'add_qty', path),
    add_entry_fee: decimalOrNull(has(o, 'add_entry_fee', path), `${path}.add_entry_fee`),
    add_entry_fee_blank_reason: why(o, 'add_entry_fee', path),
    qty_after: decimalOrNull(has(o, 'qty_after', path), `${path}.qty_after`),
    qty_after_blank_reason: why(o, 'qty_after', path),
  };
}

/** 서버 사유 객체(사유 칸 이름이 아니라 그대로 오는 것 — 예: `risk.stale_cause`) → 문장. */
function causeText(value: unknown, path: string): { cause: string | null; text: string } | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return { cause: strOrNull(opt(o, 'cause'), `${path}.cause`), text: str(has(o, 'text', path), `${path}.text`) };
}

/**
 * 매수의 손절까지 손실(서버 `risk`, 5be401b54) — 모든 수량 기준에서. 손절과 그 출처(`STOP_LINE` 신규 진입 · `LOT_STRUCTURAL_STOP` 추가
 * 매수의 로트 손절), 수량과 그 출처, 손실(매수 · 매도 수수료 · 세금 포함)과 NAV · 1R 대비. NAV 가 게시 규칙보다 오래면 `stale` 과 그 까닭.
 */
/** 줄 하나의 손익(T2 계약 10-19, 서버 값) — 그 줄에서 나가면의 손익 · 시드(NAV) 대비 bp · R bp. */
export interface LinePnl {
  price: string;
  qty: string;
  pnl: string | null;
  nav_bp: number | null;
  r_bp: number | null;
}

/** 다 나가면 — 손절 줄 전부 · 익절 줄 전부의 합(서버). */
export interface ExitAll {
  stops: { pnl: string | null; nav_bp: number | null; r_bp: number | null } | null;
  tps: { pnl: string | null; nav_bp: number | null; r_bp: number | null } | null;
}

/** 미리보기 `risk.lines`(줄 기반 주문 창 — 차수 · 손절 줄 · 익절 줄 · 다 나가면 · 본절가). 그 전 서버는 null. */
export interface RiskLines {
  legs: { price: string; qty: string; notional: string | null; fee: string | null }[];
  stop_lines: LinePnl[];
  tp_lines: LinePnl[];
  exit_all: ExitAll | null;
  breakeven_price: string | null;
  breakeven_price_blank_reason: string | null;
}

/** 호가 단위 표(T2 계약) — 시장의 구간마다 `from` 이상이면 `step`. */
export interface TickTable {
  market: string;
  bands: { from: string; step: string }[];
}

function parsePnl3(value: unknown, path: string): { pnl: string | null; nav_bp: number | null; r_bp: number | null } | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return { pnl: decimalOrNull(opt(o, 'pnl'), `${path}.pnl`), nav_bp: numOrNull(opt(o, 'nav_bp'), `${path}.nav_bp`), r_bp: numOrNull(opt(o, 'r_bp'), `${path}.r_bp`) };
}

export function parseExitAll(value: unknown, path: string): ExitAll | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return { stops: parsePnl3(opt(o, 'stops'), `${path}.stops`), tps: parsePnl3(opt(o, 'tps'), `${path}.tps`) };
}

function parseLinePnl(value: unknown, path: string): LinePnl {
  const o = obj(value, path);
  return {
    price: decimal(has(o, 'price', path), `${path}.price`),
    qty: decimal(has(o, 'qty', path), `${path}.qty`),
    pnl: decimalOrNull(opt(o, 'pnl'), `${path}.pnl`),
    nav_bp: numOrNull(opt(o, 'nav_bp'), `${path}.nav_bp`),
    r_bp: numOrNull(opt(o, 'r_bp'), `${path}.r_bp`),
  };
}

function parseRiskLines(value: unknown, path: string): RiskLines | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const many = <T,>(k: string, f: (v: unknown, p: string) => T): T[] => {
    const v = opt(o, k);
    return v === null ? [] : list(v, `${path}.${k}`, f);
  };
  return {
    legs: many('legs', (v, p) => {
      const l = obj(v, p);
      return { price: decimal(has(l, 'price', p), `${p}.price`), qty: decimal(has(l, 'qty', p), `${p}.qty`), notional: decimalOrNull(opt(l, 'notional'), `${p}.notional`), fee: decimalOrNull(opt(l, 'fee'), `${p}.fee`) };
    }),
    stop_lines: many('stop_lines', parseLinePnl),
    tp_lines: many('tp_lines', parseLinePnl),
    exit_all: parseExitAll(opt(o, 'exit_all'), `${path}.exit_all`),
    breakeven_price: decimalOrNull(opt(o, 'breakeven_price'), `${path}.breakeven_price`),
    breakeven_price_blank_reason: strOrNull(opt(o, 'breakeven_price_blank_reason'), `${path}.breakeven_price_blank_reason`),
  };
}

export function parseTickTable(value: unknown, path: string): TickTable | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return {
    market: str(has(o, 'market', path), `${path}.market`),
    bands: list(has(o, 'bands', path), `${path}.bands`, (v, p) => {
      const b = obj(v, p);
      return { from: decimal(has(b, 'from', p), `${p}.from`), step: decimal(has(b, 'step', p), `${p}.step`) };
    }),
  };
}

/**
 * 표로 한 호가 옮긴 가격(10진 글) — 올림 = 지금 구간의 단위만큼, 내림 = 그 아래 구간 경계에 걸리면 아래 구간의 단위. 표가 없거나 가격이 아니면
 * null. 서버 표를 읽어 옮길 뿐(단위를 만들지 않는다) — 소수 자리는 단위의 자리.
 */
export function tickMove(table: TickTable | null, price: string, dir: 1 | -1): string | null {
  if (!table || !table.bands.length) return null;
  const v = Number(price.replace(/,/g, ''));
  if (!Number.isFinite(v) || v <= 0) return null;
  const bands = table.bands.map((b) => ({ from: Number(b.from), step: Number(b.step), text: b.step })).sort((a, c) => a.from - c.from);
  // 올림 = 이 가격이 든 구간(from ≤ 가격)의 단위, 내림 = 이 가격 아래 구간(from < 가격)의 단위 — 경계 가격은 아래 구간 단위로 내린다.
  const pick = dir > 0 ? bands.filter((b) => b.from <= v) : bands.filter((b) => b.from < v);
  const band = pick[pick.length - 1] ?? bands[0];
  const digits = (band.text.split('.')[1] ?? '').replace(/0+$/, '').length;
  // 단위 밖 가격은 단위로 맞춰 옮긴다 — 올림 = 이 가격보다 큰 가장 가까운 단위, 내림 = 작은 가장 가까운 단위.
  const units = v / band.step;
  const k = dir > 0 ? Math.floor(units + 1e-9) + 1 : Math.ceil(units - 1e-9) - 1;
  const next = Math.round(k * band.step * 10 ** digits) / 10 ** digits;
  return next > 0 ? next.toFixed(digits) : null;
}

export interface RiskBlock {
  /** 손실이 세는 것(정민님 10-18 ③) — `ORDER` 신규 = 이 주문, `LOT_AFTER_ADD` 추가 = 추가 뒤 로트 전체. 옛 서버면 null. */
  scope: (typeof RISK_SCOPES)[number] | null;
  /** 추가 매수의 로트(보유 · 추가 · 추가 뒤 수량, 보유분 원가 · 평단 · 남은 진입 수수료) — 신규 진입 = null + 사유. */
  lot: RiskLot | null;
  lot_blank_reason: string | null;
  stop: { price: string; source: string; position_id: string | null } | null;
  stop_blank_reason: string | null;
  qty: string | null;
  qty_source: string | null;
  qty_blank_reason: string | null;
  stop_distance: string | null;
  stop_distance_blank_reason: string | null;
  loss_at_stop: string | null;
  loss_at_stop_blank_reason: string | null;
  fees: { entry: string; exit: string } | null;
  fee_in_loss: boolean;
  currency: string;
  loss_at_stop_nav_bp: number | null;
  loss_at_stop_r_bp: number | null;
  /** R 배수 글(서버 `r_text`). */
  loss_at_stop_r: string | null;
  loss_at_stop_r_blank_reason: string | null;
  nav: RiskNav | null;
  nav_blank_reason: string | null;
  r_unit: RiskUnitCell | null;
  r_unit_blank_reason: string | null;
  stale: boolean;
  stale_cause: { cause: string | null; text: string } | null;
  formula: string | null;
  /** 줄 기반 주문 창(T2 계약 10-19) — 차수 · 손절 줄 · 익절 줄의 손익 · 다 나가면 · 본절가. 그 전 서버는 null. */
  lines: RiskLines | null;
}

export interface PreviewBand {
  lower: string;
  upper: string;
  /** 기준가(직전 개장일 종가 × 오늘 기업행동). */
  reference: string;
  reference_close: string;
  reference_date: string;
  ex_day_actions: number;
}

/** 토스 실거래 계좌의 증권사 한도(브로커 뷰 `toss_order_limits.v1`) — 값마다 없으면 그 사유. */
export interface BrokerLimits {
  /** 어느 계좌의 값인가(브로커 뷰가 읽는 토스 계좌). */
  basis: string;
  /** 브로커 뷰가 읽은 시각. */
  observed_at: string | null;
  /** 15분 넘게 지난 값. */
  stale: boolean;
  sellable_quantity: string | null;
  sellable_quantity_blank_reason: string | null;
  /** 소수 비율(`0.00015` = 0.015 %). */
  commission_rate: string | null;
  commission_rate_blank_reason: string | null;
  price_limit: { upper: string | null; lower: string | null; currency: string | null; read_on: string | null } | null;
  price_limit_blank_reason: string | null;
}

/**
 * 플레이북 진입(눌림 · 돌파)의 존과 무효선 X — 러너가 게시한 합류 띠(HEALTHY 만, 가격을 품은 띠 · 없으면 아래 지지 띠)의 하단을
 * 호가 단위로 내린 값, 러너와 같은 함수(de `playbook_band_of` · `playbook_x`). 러너는 판단 회차에 자기 보기로 다시 정하므로 추정이다.
 */
export interface PlaybookZone {
  playbook: string;
  x: string;
  zone: { lo: string; hi: string; holds_price: boolean };
  observed_at: string | null;
  /** 진입가(지정가)와 그 종류 — 아직 없으면 null. */
  entry: { price: string; kind: 'LIMIT' } | null;
  /** X 가 진입가 아래인가 — 아니면 러너가 거부한다. 진입가가 없으면 null. */
  below_entry: boolean | null;
}

/**
 * 추격 상한 가격(매수만, v1 `market_ceiling` 의 뒤) — 매도 1호가 × (1 + 사람 주문 패키지 추격 상한), 호가 단위로 내림, 국장은 오늘
 * 상한가에서 멈춤. 창이 지정가로 고를 수 있는 값이지 주문 방식이 아니다 — 보낸 지정가는 그대로 나간다(러너가 다시 정하지 않음).
 */
export interface ChaseLimit {
  price: string;
  /** 멈추는 오늘 상한가(국장, 제한폭을 알 때) — 없으면 null(미장 · 제한폭 미정). */
  upper_limit: string | null;
  at_upper: boolean;
  cap_ppm: number;
  /** 추격 상한(%, 패키지 값). */
  cap_pct: number;
  package: string;
  estimate: boolean;
  basis: { kind: 'BEST_ASK'; ask: string; observed_at: string | null; source: string };
}

/** 지금 쓸 수 있는 양(`sizing.capacity`) — 매수 = 주문 가능 현금, 매도 = 매도 가능 수량. */
export interface SizingCapacity {
  amount: string;
  unit: 'KRW' | 'USD' | 'SHARES';
  /** 어디서 읽었나(서버 코드 — `SHADOW_LEDGER_CASH` · `EXECD_BROKER_CASH` · `BOOK_HOLDING_LESS_WORKING_SELLS` · `BOOK_AND_TOSS_SELLABLE`). */
  source: string;
  as_of: string | null;
}

/** 슬라이더 눈금 하나 — 그 몫으로 서버가 정한 주 수와 필요 현금(매도는 null + 사유). */
export interface SizingStep {
  pct_bp: number;
  qty: string | null;
  qty_blank_reason: string | null;
  cash_needed: string | null;
  cash_needed_blank_reason: string | null;
}

/** 주문이 만나는 상한(깎은 값이 아니라 걸리는 상한 — 수량은 깎지 않고 사전 검사가 거부 · 확인). */
export interface SizingLimit {
  /** 서버 코드(`INSUFFICIENT_BUYING_POWER` · `VENUE_ORDER_NOTIONAL_CAP` …). */
  code: string;
  qty_cap: string;
}

/** 지정가가 바로 체결되는 쪽 최우선 호가(매수 = 매도 1호가, 매도 = 매수 1호가)에서 벗어난 정도 — 서버 판정. */
export interface Deviation {
  /** 부호 있는 bp(0 쪽으로 버림) — 양수 = 바로 체결 쪽(매수가 매도 1호가 위 · 매도가 매수 1호가 아래), 음수 = 기다리는 쪽. */
  bp: number;
  ticks: number;
  /** 틱 수를 세다 멈춘 값(그 이상). */
  ticks_capped: boolean;
  /** 창이 확인 단계를 하나 더 받는가 — 서버가 문턱(confirm_at)으로 판정. 화면은 문턱과 다시 견주지 않는다. */
  needs_confirm: boolean;
  /** 바로 체결되는 쪽인가(호가를 넘음) — 기다리는 쪽 지정가는 거리와 상관없이 확인을 묻지 않는다(서버). 옛 응답은 null. */
  aggressive: boolean | null;
  /** 서버가 이 거리를 말로(바로 체결 쪽 · 호가 그대로 · 기다리는 쪽). */
  note: string | null;
  basis: 'BEST_ASK' | 'BEST_BID';
  quote: string;
  observed_at: string | null;
  /** 서버 문턱(표시용, [U]). */
  confirm_at: { bp: number; ticks: number };
}

/** 수량(`sizing`, C1 — 서버가 주 수를 정한다). 값마다 없으면 그 사유. */
export interface Sizing {
  basis: QtyBasis | null;
  /** RISK_R: 물은 R 배수(bp). 다른 기준이면 null. */
  r_bp: number | null;
  risk_r: RiskR | null;
  risk_r_blank_reason: string | null;
  basis_blank_reason: string | null;
  pct_bp: number | null;
  amount: string | null;
  capacity: SizingCapacity | null;
  capacity_blank_reason: string | null;
  /** 정수 주(문자열). */
  qty: string | null;
  qty_blank_reason: string | null;
  notional: string | null;
  notional_blank_reason: string | null;
  fee: string | null;
  fee_blank_reason: string | null;
  cash_needed: string | null;
  cash_needed_blank_reason: string | null;
  pct_bp_effective: number | null;
  pct_bp_effective_blank_reason: string | null;
  steps: SizingStep[] | null;
  steps_blank_reason: string | null;
  /** 1주 금액(매수 = 가격 + 수수료). */
  min_amount: string | null;
  min_amount_blank_reason: string | null;
  limits_applied: SizingLimit[];
  limits_scope: string;
  deviation: Deviation | null;
  deviation_blank_reason: string | null;
  /**
   * 서버 주문 문이 두 번째 확인(`confirm_deviation: true`)을 요구하는가 — 문 자신의 규칙(needs_confirm 또는 잴 수 없는 거리). 창은 이
   * 값으로만 확인을 받는다(다시 견주지 않음). 지정가 전 · 옛 응답은 null.
   */
  deviation_confirm_required: boolean | null;
  deviation_confirm_required_blank_reason: string | null;
  sized_at: string | null;
  /**
   * 위험 R 의 합계(T2 계약 10-19 — 0.5R · 1R): 이 표의 차수 비율 · 손절 줄을 지킨 합계 수량과 차수마다 수량. 그 전 서버는 빈 목록,
   * 정하지 못한 R 은 `total_qty` null 과 그 사유.
   */
  qty_at_r: { r_bp: number; total_qty: string | null; legs_qty: string[]; blank_reason: string | null }[];
}

export interface OrderPreview {
  account_id: string;
  lane: 'SHADOW' | 'PAPER' | 'LIVE';
  order_type: 'LIMIT';
  inputs: { side: 'BUY' | 'SELL'; price: string | null; qty: string | null; qty_basis: QtyBasis | null; position_id: string | null };
  tick: PreviewTick | null;
  tick_blank_reason: string | null;
  band: PreviewBand | null;
  band_blank_reason: string | null;
  fee: { amount: string; currency: string } | null;
  fee_blank_reason: string | null;
  broker_cash: BrokerCash | null;
  broker_cash_blank_reason: string | null;
  broker_limits: BrokerLimits | null;
  broker_limits_blank_reason: string | null;
  /** 매수만 — 아니면 null 과 그 사유. */
  chase_limit: ChaseLimit | null;
  chase_limit_blank_reason: string | null;
  /** 지정가 기본값 — 바로 체결되는 쪽 최우선 호가(서버). 없으면 null 과 그 사유. */
  default_price: DefaultPrice | null;
  default_price_blank_reason: string | null;
  /** 매수의 손절까지 손실(서버) — 매도는 null(NOT_APPLICABLE). */
  risk: RiskBlock | null;
  risk_blank_reason: string | null;
  sizing: Sizing;
  /** 플레이북 매수만 — 아니면 null 과 그 사유(러너의 거부 말 포함). */
  playbook_zone: PlaybookZone | null;
  playbook_zone_blank_reason: string | null;
  /**
   * 주문 문 판정(G2-T3 L5) — 같은 요청을 러너의 문 규칙(보유 로트의 손절 · 나가는 중 · 보호 차례, 가격 제한폭)으로 미리 판정한 서버
   * 값 그대로. 화면은 규칙을 다시 판정하지 않는다. 매도 · 가격 없음 · 장부를 못 읽음 = null + 사유, 그 전 서버(칸 없음)도 null.
   */
  door: { verdict: 'ALLOWED' | 'REFUSED'; code: string | null; text: string; detail: string | null } | null;
  door_blank_reason: string | null;
  buying_power_rule: string;
  gaps: { field: string; reason: string }[];
  /** 호가 단위 표(T2 계약 10-19) — 줄마다 ▲▼. 그 전 서버는 null. */
  tick_table: TickTable | null;
}

/** 사유 칸 — 값이 null 일 때만 서버가 싣는다(`reason_nulls`), 있으면 그 문장. */
const why = (o: Obj, key: string, path: string): string | null => strOrNull(opt(o, `${key}_blank_reason`), `${path}.${key}_blank_reason`);

function parseData(value: unknown, path: string): OrderPreview {
  const o = obj(value, path);
  const tick = has(o, 'tick', path);
  const band = has(o, 'band', path);
  const fee = has(o, 'fee', path);
  const inputs = obj(has(o, 'inputs', path), `${path}.inputs`);
  const ip = `${path}.inputs`;
  return {
    account_id: str(has(o, 'account_id', path), `${path}.account_id`),
    lane: oneOf(has(o, 'lane', path), `${path}.lane`, ['SHADOW', 'PAPER', 'LIVE'] as const),
    order_type: oneOf(has(o, 'order_type', path), `${path}.order_type`, ['LIMIT'] as const),
    inputs: {
      side: oneOf(has(inputs, 'side', ip), `${ip}.side`, ['BUY', 'SELL'] as const),
      price: decimalOrNull(has(inputs, 'price', ip), `${ip}.price`),
      qty: decimalOrNull(has(inputs, 'qty', ip), `${ip}.qty`),
      qty_basis: oneOfOrNull(has(inputs, 'qty_basis', ip), `${ip}.qty_basis`, QTY_BASES),
      position_id: strOrNull(has(inputs, 'position_id', ip), `${ip}.position_id`),
    },
    tick:
      tick === null
        ? null
        : (() => {
            const t = obj(tick, `${path}.tick`);
            const aligned = boolOrNull(has(t, 'aligned', `${path}.tick`), `${path}.tick.aligned`);
            return {
              size: decimal(has(t, 'size', `${path}.tick`), `${path}.tick.size`),
              aligned: aligned === true,
              down: decimal(has(t, 'down', `${path}.tick`), `${path}.tick.down`),
              up: decimal(has(t, 'up', `${path}.tick`), `${path}.tick.up`),
              prev: decimalOrNull(opt(t, 'prev'), `${path}.tick.prev`),
              prev_blank_reason: why(t, 'prev', `${path}.tick`),
              next: decimalOrNull(opt(t, 'next'), `${path}.tick.next`),
              next_blank_reason: why(t, 'next', `${path}.tick`),
            };
          })(),
    tick_blank_reason: why(o, 'tick', path),
    band:
      band === null
        ? null
        : (() => {
            const b = obj(band, `${path}.band`);
            const bp = `${path}.band`;
            return {
              lower: decimal(has(b, 'lower', bp), `${bp}.lower`),
              upper: decimal(has(b, 'upper', bp), `${bp}.upper`),
              reference: decimal(has(b, 'reference', bp), `${bp}.reference`),
              reference_close: decimal(has(b, 'reference_close', bp), `${bp}.reference_close`),
              reference_date: str(has(b, 'reference_date', bp), `${bp}.reference_date`),
              ex_day_actions: num(has(b, 'ex_day_actions', bp), `${bp}.ex_day_actions`),
            };
          })(),
    band_blank_reason: why(o, 'band', path),
    fee:
      fee === null
        ? null
        : (() => {
            const f = obj(fee, `${path}.fee`);
            return { amount: decimal(has(f, 'amount', `${path}.fee`), `${path}.fee.amount`), currency: str(has(f, 'currency', `${path}.fee`), `${path}.fee.currency`) };
          })(),
    fee_blank_reason: why(o, 'fee', path),
    broker_cash: parseBrokerCash(has(o, 'broker_cash', path), `${path}.broker_cash`),
    broker_cash_blank_reason: why(o, 'broker_cash', path),
    broker_limits: parseBrokerLimits(has(o, 'broker_limits', path), `${path}.broker_limits`),
    broker_limits_blank_reason: why(o, 'broker_limits', path),
    chase_limit: parseChase(has(o, 'chase_limit', path), `${path}.chase_limit`),
    chase_limit_blank_reason: why(o, 'chase_limit', path),
    default_price: parseDefaultPrice(opt(o, 'default_price'), `${path}.default_price`),
    default_price_blank_reason: why(o, 'default_price', path),
    risk: parseRisk(opt(o, 'risk'), `${path}.risk`),
    risk_blank_reason: why(o, 'risk', path),
    sizing: parseSizing(has(o, 'sizing', path), `${path}.sizing`),
    playbook_zone: parsePlaybookZone(has(o, 'playbook_zone', path), `${path}.playbook_zone`),
    playbook_zone_blank_reason: why(o, 'playbook_zone', path),
    door: (() => {
      const v = opt(o, 'door');
      if (v === null) return null;
      const d = obj(v, `${path}.door`);
      const dp = `${path}.door`;
      return {
        verdict: oneOf(has(d, 'verdict', dp), `${dp}.verdict`, ['ALLOWED', 'REFUSED'] as const),
        code: strOrNull(opt(d, 'code'), `${dp}.code`),
        text: str(has(d, 'text', dp), `${dp}.text`),
        detail: strOrNull(opt(d, 'detail'), `${dp}.detail`),
      };
    })(),
    door_blank_reason: why(o, 'door', path),
    buying_power_rule: str(has(o, 'buying_power_rule', path), `${path}.buying_power_rule`),
    tick_table: parseTickTable(opt(o, 'tick_table'), `${path}.tick_table`),
    gaps: list(has(o, 'gaps', path), `${path}.gaps`, (g, p) => {
      const go = obj(g, p);
      return { field: str(has(go, 'field', p), `${p}.field`), reason: str(has(go, 'reason', p), `${p}.reason`) };
    }),
  };
}

function parseSizing(value: unknown, path: string): Sizing {
  const o = obj(value, path);
  const capacity = has(o, 'capacity', path);
  const steps = has(o, 'steps', path);
  const deviation = has(o, 'deviation', path);
  return {
    basis: oneOfOrNull(has(o, 'basis', path), `${path}.basis`, QTY_BASES),
    r_bp: numOrNull(opt(o, 'r_bp'), `${path}.r_bp`),
    risk_r: parseRiskR(opt(o, 'risk_r'), `${path}.risk_r`),
    risk_r_blank_reason: why(o, 'risk_r', path),
    basis_blank_reason: why(o, 'basis', path),
    pct_bp: numOrNull(has(o, 'pct_bp', path), `${path}.pct_bp`),
    amount: decimalOrNull(has(o, 'amount', path), `${path}.amount`),
    capacity:
      capacity === null
        ? null
        : (() => {
            const c = obj(capacity, `${path}.capacity`);
            const cp = `${path}.capacity`;
            return {
              amount: decimal(has(c, 'amount', cp), `${cp}.amount`),
              unit: oneOf(has(c, 'unit', cp), `${cp}.unit`, ['KRW', 'USD', 'SHARES'] as const),
              source: str(has(c, 'source', cp), `${cp}.source`),
              as_of: strOrNull(has(c, 'as_of', cp), `${cp}.as_of`),
            };
          })(),
    capacity_blank_reason: why(o, 'capacity', path),
    qty: decimalOrNull(has(o, 'qty', path), `${path}.qty`),
    qty_blank_reason: why(o, 'qty', path),
    notional: decimalOrNull(has(o, 'notional', path), `${path}.notional`),
    notional_blank_reason: why(o, 'notional', path),
    fee: decimalOrNull(has(o, 'fee', path), `${path}.fee`),
    fee_blank_reason: why(o, 'fee', path),
    cash_needed: decimalOrNull(has(o, 'cash_needed', path), `${path}.cash_needed`),
    cash_needed_blank_reason: why(o, 'cash_needed', path),
    pct_bp_effective: numOrNull(has(o, 'pct_bp_effective', path), `${path}.pct_bp_effective`),
    pct_bp_effective_blank_reason: why(o, 'pct_bp_effective', path),
    steps:
      steps === null
        ? null
        : list(steps, `${path}.steps`, (s, p) => {
            const so = obj(s, p);
            return {
              pct_bp: num(has(so, 'pct_bp', p), `${p}.pct_bp`),
              qty: decimalOrNull(has(so, 'qty', p), `${p}.qty`),
              qty_blank_reason: why(so, 'qty', p),
              cash_needed: decimalOrNull(has(so, 'cash_needed', p), `${p}.cash_needed`),
              cash_needed_blank_reason: why(so, 'cash_needed', p),
            };
          }),
    steps_blank_reason: why(o, 'steps', path),
    min_amount: decimalOrNull(has(o, 'min_amount', path), `${path}.min_amount`),
    min_amount_blank_reason: why(o, 'min_amount', path),
    limits_applied: list(has(o, 'limits_applied', path), `${path}.limits_applied`, (l, p) => {
      const lo = obj(l, p);
      return { code: str(has(lo, 'code', p), `${p}.code`), qty_cap: decimal(has(lo, 'qty_cap', p), `${p}.qty_cap`) };
    }),
    limits_scope: str(has(o, 'limits_scope', path), `${path}.limits_scope`),
    deviation: deviation === null ? null : parseDeviation(deviation, `${path}.deviation`),
    deviation_blank_reason: why(o, 'deviation', path),
    deviation_confirm_required: boolOrNull(opt(o, 'deviation_confirm_required'), `${path}.deviation_confirm_required`),
    deviation_confirm_required_blank_reason: why(o, 'deviation_confirm_required', path),
    sized_at: strOrNull(has(o, 'sized_at', path), `${path}.sized_at`),
    qty_at_r: (() => {
      const v = opt(o, 'qty_at_r');
      if (v === null) return [];
      return list(v, `${path}.qty_at_r`, (r, p) => {
        const ro = obj(r, p);
        const legs = opt(ro, 'legs_qty');
        return {
          r_bp: num(has(ro, 'r_bp', p), `${p}.r_bp`),
          total_qty: decimalOrNull(opt(ro, 'total_qty'), `${p}.total_qty`),
          legs_qty: legs === null ? [] : list(legs, `${p}.legs_qty`, (q, qp) => decimal(q, qp)),
          blank_reason: strOrNull(opt(ro, 'total_qty_blank_reason'), `${p}.total_qty_blank_reason`),
        };
      });
    })(),
  };
}

function parseRiskR(value: unknown, path: string): RiskR | null {
  if (value === null) return null;
  const o = obj(value, path);
  const unit = has(o, 'r_unit', path);
  const nav = has(o, 'nav', path);
  const fee = has(o, 'fee_in_loss', path);
  if (typeof fee !== 'boolean') fail(`${path}.fee_in_loss`, '불리언', fee);
  return {
    r_bp: num(has(o, 'r_bp', path), `${path}.r_bp`),
    r_multiple: str(has(o, 'r_multiple', path), `${path}.r_multiple`),
    r_unit: parseUnit(unit, `${path}.r_unit`),
    r_unit_blank_reason: why(o, 'r_unit', path),
    nav: parseNav(nav, `${path}.nav`),
    nav_blank_reason: why(o, 'nav', path),
    stop_line: decimalOrNull(has(o, 'stop_line', path), `${path}.stop_line`),
    stop_line_blank_reason: why(o, 'stop_line', path),
    stop_source: strOrNull(opt(o, 'stop_source'), `${path}.stop_source`),
    fees: parseFees(opt(o, 'fees'), `${path}.fees`),
    stop_distance: decimalOrNull(has(o, 'stop_distance', path), `${path}.stop_distance`),
    stop_distance_blank_reason: why(o, 'stop_distance', path),
    loss_budget: decimalOrNull(has(o, 'loss_budget', path), `${path}.loss_budget`),
    loss_budget_blank_reason: why(o, 'loss_budget', path),
    loss_at_stop: decimalOrNull(has(o, 'loss_at_stop', path), `${path}.loss_at_stop`),
    loss_at_stop_blank_reason: why(o, 'loss_at_stop', path),
    loss_at_stop_r_bp: numOrNull(has(o, 'loss_at_stop_r_bp', path), `${path}.loss_at_stop_r_bp`),
    loss_at_stop_nav_bp: numOrNull(has(o, 'loss_at_stop_nav_bp', path), `${path}.loss_at_stop_nav_bp`),
    fee_in_loss: fee,
    formula: str(has(o, 'formula', path), `${path}.formula`),
  };
}

/** R 배수 bp → 글(`5000` → `0.5R`) — 서버 bp 의 단위만 바꾼다(정수 산술). */
export function rText(rBp: number): string {
  const whole = Math.trunc(rBp / 10000);
  const frac = String(Math.abs(rBp % 10000)).padStart(4, '0').replace(/0+$/, '');
  return `${rBp < 0 ? '−' : ''}${Math.abs(whole)}${frac ? `.${frac}` : ''}R`;
}

function parseDeviation(value: unknown, path: string): Deviation {
  const o = obj(value, path);
  const at = obj(has(o, 'confirm_at', path), `${path}.confirm_at`);
  const capped = boolOrNull(has(o, 'ticks_capped', path), `${path}.ticks_capped`);
  // 확인 여부가 null 인 호가 거리는 계약 위반 — 화면이 확인을 짐작하지 않는다.
  const confirm = has(o, 'needs_confirm', path);
  if (typeof confirm !== 'boolean') fail(`${path}.needs_confirm`, '불리언', confirm);
  return {
    bp: num(has(o, 'bp', path), `${path}.bp`),
    ticks: num(has(o, 'ticks', path), `${path}.ticks`),
    ticks_capped: capped === true,
    needs_confirm: confirm,
    aggressive: boolOrNull(opt(o, 'aggressive'), `${path}.aggressive`),
    note: strOrNull(opt(o, 'note'), `${path}.note`),
    basis: oneOf(has(o, 'basis', path), `${path}.basis`, ['BEST_ASK', 'BEST_BID'] as const),
    quote: decimal(has(o, 'quote', path), `${path}.quote`),
    observed_at: strOrNull(has(o, 'observed_at', path), `${path}.observed_at`),
    confirm_at: { bp: num(has(at, 'bp', `${path}.confirm_at`), `${path}.confirm_at.bp`), ticks: num(has(at, 'ticks', `${path}.confirm_at`), `${path}.confirm_at.ticks`) },
  };
}

function parsePlaybookZone(value: unknown, path: string): PlaybookZone | null {
  if (value === null) return null;
  const o = obj(value, path);
  const z = obj(has(o, 'zone', path), `${path}.zone`);
  const zp = `${path}.zone`;
  const entry = has(o, 'entry', path);
  const holds = boolOrNull(has(z, 'holds_price', zp), `${zp}.holds_price`);
  return {
    playbook: str(has(o, 'playbook', path), `${path}.playbook`),
    x: decimal(has(o, 'x', path), `${path}.x`),
    zone: { lo: decimal(has(z, 'lo', zp), `${zp}.lo`), hi: decimal(has(z, 'hi', zp), `${zp}.hi`), holds_price: holds === true },
    observed_at: strOrNull(has(o, 'observed_at', path), `${path}.observed_at`),
    entry:
      entry === null
        ? null
        : (() => {
            const e = obj(entry, `${path}.entry`);
            return {
              price: decimal(has(e, 'price', `${path}.entry`), `${path}.entry.price`),
              kind: oneOf(has(e, 'kind', `${path}.entry`), `${path}.entry.kind`, ['LIMIT'] as const),
            };
          })(),
    below_entry: boolOrNull(has(o, 'below_entry', path), `${path}.below_entry`),
  };
}

function parseChase(value: unknown, path: string): ChaseLimit | null {
  if (value === null) return null;
  const o = obj(value, path);
  const b = obj(has(o, 'basis', path), `${path}.basis`);
  const bp = `${path}.basis`;
  const estimate = boolOrNull(has(o, 'estimate', path), `${path}.estimate`);
  return {
    price: decimal(has(o, 'price', path), `${path}.price`),
    upper_limit: decimalOrNull(has(o, 'upper_limit', path), `${path}.upper_limit`),
    at_upper: boolOrNull(has(o, 'at_upper', path), `${path}.at_upper`) === true,
    cap_ppm: num(has(o, 'cap_ppm', path), `${path}.cap_ppm`),
    cap_pct: num(has(o, 'cap_pct', path), `${path}.cap_pct`),
    package: str(has(o, 'package', path), `${path}.package`),
    estimate: estimate !== false,
    basis: {
      kind: oneOf(has(b, 'kind', bp), `${bp}.kind`, ['BEST_ASK'] as const),
      ask: decimal(has(b, 'ask', bp), `${bp}.ask`),
      observed_at: strOrNull(has(b, 'observed_at', bp), `${bp}.observed_at`),
      source: str(has(b, 'source', bp), `${bp}.source`),
    },
  };
}

function parseBrokerLimits(value: unknown, path: string): BrokerLimits | null {
  if (value === null) return null;
  const o = obj(value, path);
  const limit = opt(o, 'price_limit');
  return {
    basis: str(has(o, 'basis', path), `${path}.basis`),
    observed_at: strOrNull(opt(o, 'observed_at'), `${path}.observed_at`),
    stale: opt(o, 'stale') === true,
    sellable_quantity: decimalOrNull(opt(o, 'sellable_quantity'), `${path}.sellable_quantity`),
    sellable_quantity_blank_reason: strOrNull(opt(o, 'sellable_quantity_blank_reason'), `${path}.sellable_quantity_blank_reason`),
    commission_rate: decimalOrNull(opt(o, 'commission_rate'), `${path}.commission_rate`),
    commission_rate_blank_reason: strOrNull(opt(o, 'commission_rate_blank_reason'), `${path}.commission_rate_blank_reason`),
    price_limit:
      limit === null
        ? null
        : (() => {
            const l = obj(limit, `${path}.price_limit`);
            const lp = `${path}.price_limit`;
            return {
              upper: decimalOrNull(opt(l, 'upper'), `${lp}.upper`),
              lower: decimalOrNull(opt(l, 'lower'), `${lp}.lower`),
              currency: strOrNull(opt(l, 'currency'), `${lp}.currency`),
              read_on: strOrNull(opt(l, 'read_on'), `${lp}.read_on`),
            };
          })(),
    price_limit_blank_reason: strOrNull(opt(o, 'price_limit_blank_reason'), `${path}.price_limit_blank_reason`),
  };
}

/** 소수 비율 → 백분율 글(`0.00015` → `0.015%`) — 서버 값의 표기만 바꾼다. */
export function rateText(rate: string): string {
  const pct = (Number(rate) * 100).toFixed(4).replace(/0+$/, '').replace(/\.$/, '');
  return `${pct}%`;
}

/** bp → 백분율 글(`325` → `3.25%`, `-40` → `−0.4%`) — 서버 bp 의 단위만 바꾼다. */
export function bpText(bp: number): string {
  const pct = (Math.abs(bp) / 100).toFixed(2).replace(/0+$/, '').replace(/\.$/, '');
  return `${bp < 0 ? '−' : ''}${pct}%`;
}

/** 10진 문자열의 소수 끝 0 을 지운다(`412.5800` → `412.58`, `72100` 그대로) — 서버 `fixed()` 는 시장 자릿수를 다 채운다. */
export function trimDecimal(value: string): string {
  if (!value.includes('.')) return value;
  return value.replace(/0+$/, '').replace(/\.$/, '');
}

/**
 * 호가 거리 한 줄 — 서버 `deviation` 을 말로만 옮긴다(부호 → 위/아래, bp → %, 틱 수). 양수 bp = 바로 체결 쪽(매수는 매도 1호가 위,
 * 매도는 매수 1호가 아래).
 */
export function deviationText(d: Deviation): string {
  const quote = d.basis === 'BEST_ASK' ? '매도 1호가' : '매수 1호가';
  const ticks = d.ticks_capped ? `${d.ticks}틱 이상` : `${d.ticks}틱`;
  if (d.bp === 0 && d.ticks === 0) return `${quote} ${trimDecimal(d.quote)} 그대로`;
  // 가격이 호가보다 위인가: 매수는 양수 bp, 매도는 음수 bp.
  const above = d.basis === 'BEST_ASK' ? d.bp > 0 : d.bp < 0;
  return `${quote} ${trimDecimal(d.quote)}보다 ${bpText(Math.abs(d.bp))} · ${ticks} ${above ? '위' : '아래'}`;
}

export type OrderPreviewEnvelope = Envelope<typeof ORDER_PREVIEW_SCHEMA, OrderPreview>;

export function parseOrderPreview(raw: unknown): OrderPreviewEnvelope {
  return parseEnvelope(raw, ORDER_PREVIEW_SCHEMA, parseData);
}

/** 미리보기 질의 — 값은 있을 때만 싣는다(서버가 없는 칸에 그 사유를 적는다). */
export interface OrderPreviewQuery {
  market: string;
  symbol: string;
  account: string;
  side: 'BUY' | 'SELL';
  price: string | null;
  /** 수량 기준 — SHARES 는 `qty`, AMOUNT 는 `amount`, CASH_PCT 는 `pct_bp`(이 셋 밖은 보내지 않는다 — RISK_R 은 서버가 거부). */
  basis?: QtyBasis | null;
  qty?: string | null;
  /** CASH_PCT: 가용의 몫, bp 1–10000. */
  pct_bp?: number | null;
  /** AMOUNT: 계좌 통화 금액(10진 문자열). */
  amount?: string | null;
  /** RISK_R: R 배수, bp(1R = 10000, 1–100000). 손절선은 `stop_line`(플레이북 존과 같은 인자). */
  r_bp?: number | null;
  /**
   * 로트(`<계좌>:<로트>`) — 매도: 파는 로트(그 로트의 매도 가능 수량이 가용), 매수: 추가 매수(그 로트의 손절로 손실을 셈 — stop_line ·
   * playbook 은 싣지 않는다). 신규 진입에는 싣지 않는다.
   */
  position_id?: string | null;
  /** 플레이북 매수(PB_PULL · PB_BRK)와 그 손절선 — 서버가 존과 무효선 X 를 미리 본다. */
  playbook?: string | null;
  stop_line?: string | null;
  /**
   * 줄 기반 주문 창(T2 계약 10-19) — 매수 차수 1–5 · 손절 줄 1–3 · 익절 줄 0–3 · 무효(종가). 실으면 서버가 `risk.lines`(줄마다 손익 ·
   * 다 나가면 · 본절가)와 문 판정을 표 전체로 낸다. 차수를 실으면 `qty` 는 싣지 않는다(가격은 1차 — 호가 단위 · 수량 눈금의 기준).
   */
  legs?: { price: string; qty: string }[];
  stops?: { price: string; qty: string }[];
  tps?: { price: string; qty: string }[];
  invalidation?: string | null;
}

/** 미리보기 주소 — 지정가만이라 `order_type` 은 싣지 않는다(서버 기본 = LIMIT). */
export function orderPreviewPath(q: OrderPreviewQuery): string {
  const p = new URLSearchParams({ market: q.market, symbol: q.symbol, account: q.account, side: q.side });
  // 매수 + position_id = 추가 매수(그 로트의 손절 · 관리) — stop_line · playbook 과 함께 보내면 서버가 422.
  const add = q.side === 'BUY' && !!q.position_id;
  if (!add && q.playbook && q.playbook !== 'none') p.set('playbook', q.playbook);
  if (!add && q.stop_line) p.set('stop_line', q.stop_line);
  if (q.price) p.set('price', q.price);
  const lines = !!q.legs?.length;
  const basis = q.basis ?? (q.qty ? 'SHARES' : null);
  if (basis === 'SHARES' && q.qty && !lines) p.set('qty', q.qty);
  for (const l of q.legs ?? []) p.append('leg', `${l.price}:${l.qty}`);
  if (!add) for (const l of q.stops ?? []) p.append('stop', `${l.price}:${l.qty}`);
  if (!add) for (const l of q.tps ?? []) p.append('tp', `${l.price}:${l.qty}`);
  if (!add && q.invalidation) p.set('invalidation', q.invalidation);
  if (basis === 'AMOUNT' && q.amount) {
    p.set('qty_basis', 'AMOUNT');
    p.set('amount', q.amount);
  }
  if (basis === 'CASH_PCT' && q.pct_bp !== null && q.pct_bp !== undefined && q.pct_bp >= 1) {
    p.set('qty_basis', 'CASH_PCT');
    p.set('pct_bp', String(Math.min(10000, Math.round(q.pct_bp))));
  }
  // RISK_R 은 매수만(서버 DESK_RISK_R_BUY_ONLY) — qty · pct_bp · amount 와 함께 보내지 않는다.
  if (basis === 'RISK_R' && q.side === 'BUY' && q.r_bp !== null && q.r_bp !== undefined && Number.isInteger(q.r_bp) && q.r_bp >= 1 && q.r_bp <= R_BP_MAX) {
    p.set('qty_basis', 'RISK_R');
    p.set('r_bp', String(q.r_bp));
  }
  if (q.position_id) p.set('position_id', q.position_id);
  return `/api/v1/instrument/order-preview?${p}`;
}
