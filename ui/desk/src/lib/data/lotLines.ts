/**
 * 로트의 줄(T2 계약 10-19 — 줄 기반 주문 창) — `ui.runtime_position.v1` `position.lines` · `ui.sell_slot.v1` lots[] 의 같은 `lines`
 * 객체(보유 목록 positions[] 에는 없음 — T2 35cbb9fce): 줄 수량 · 본절가 · 매수 차수(상태) · 손절 줄(바닥 · 손절/본절 · 줄마다 손익) · 익절 줄(걸림 · 기다림 · 손절 가까움) ·
 * 걸린 익절 번호 · 무효(종가, 판정) · 다 나가면. 값은 서버 그대로 — null 이면 그 칸의 `*_blank_reason`. `lines` 자체가 null(수수료표 없음 ·
 * 보유 진입 수수료 못 읽음)이면 옆의 `lines_blank_reason` — 일부만 있는 객체는 없다.
 */
import { has, list, numOrNull, obj, oneOf, opt, str, strOrNull, type Obj } from './guard';
import { decimal, decimalOrNull } from './runtime';

export const LEG_STATES = ['PLANNED', 'WORKING', 'FILLED', 'WITHDRAWN_BELOW_STOP', 'ENDED'] as const;
export const STOP_LINE_STATES = ['STOP', 'BREAKEVEN'] as const;
export const TP_LINE_STATUSES = ['RESTING', 'WAITING', 'NEAR_STOP', 'FILLED'] as const;
/** 차수를 건 쪽 — 사람의 차수 · 시스템 사다리 칸(시스템 칸은 사람이 지우는 차수가 아님). */
export const LEG_WHO = ['PERSON', 'SYSTEM'] as const;

export interface Pnl3 {
  pnl: string | null;
  nav_bp: number | null;
  r_bp: number | null;
}

export interface LineLeg {
  n: number;
  price: string;
  qty: string;
  filled: string;
  state: (typeof LEG_STATES)[number];
  /** 그 전 서버 = null. */
  who: (typeof LEG_WHO)[number] | null;
  /** 세션 끝에 끝난 당일 차수가 다음 세션에 다시 걸림(PLANNED 와 함께). */
  carried: boolean;
  intent_id: string | null;
  ended_cause: string | null;
}

export interface StopLineRow {
  n: number;
  price: string;
  qty: string;
  /** 올리기만 — 이 줄이 내려갈 수 없는 가격(서버). */
  floor: string | null;
  /** 손절 · 본절(서버 판정 — 화면은 이름만 고른다). */
  state: (typeof STOP_LINE_STATES)[number];
  sells_now: boolean | null;
  selling: boolean | null;
  pnl_at_line: string | null;
  pnl_at_line_nav_bp: number | null;
  pnl_at_line_r_bp: number | null;
}

export interface TpLineRow {
  n: number;
  price: string;
  qty: string;
  status: (typeof TP_LINE_STATUSES)[number] | null;
  status_reason: { code: string; args: Record<string, unknown> } | null;
  intent_id: string | null;
  pnl_at_line: string | null;
  pnl_at_line_nav_bp: number | null;
  pnl_at_line_r_bp: number | null;
}

export interface LotLines {
  line_qty: string | null;
  breakeven_price: string | null;
  breakeven_price_blank_reason: string | null;
  /** 본절가가 선 바탕 — HELD_AND_LEGS(보유 + 대기 차수). */
  breakeven_basis: string | null;
  legs: LineLeg[];
  stop_lines: StopLineRow[];
  tp_lines: TpLineRow[];
  /** 지금 걸린 익절 줄 번호(없으면 null). */
  tp_resting: number | null;
  invalidation: { price: string; qty: string; judged: { date: string; price: string; broken: boolean } | null } | null;
  invalidation_blank_reason: string | null;
  exit_all: { stops: Pnl3 | null; tps: Pnl3 | null; basis: string | null; nav: string | null; r_unit: string | null } | null;
  exit_all_blank_reason: string | null;
}

const why = (o: Obj, key: string, path: string): string | null => strOrNull(opt(o, `${key}_blank_reason`), `${path}.${key}_blank_reason`);
const boolish = (v: unknown): boolean | null => (typeof v === 'boolean' ? v : null);

function pnl3(value: unknown, path: string): Pnl3 | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return { pnl: decimalOrNull(opt(o, 'pnl'), `${path}.pnl`), nav_bp: numOrNull(opt(o, 'nav_bp'), `${path}.nav_bp`), r_bp: numOrNull(opt(o, 'r_bp'), `${path}.r_bp`) };
}

/** 서버 `lines` — 칸이 없으면(그 전 서버) null. */
export function parseLotLines(value: unknown, path: string): LotLines | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const many = <T,>(k: string, f: (v: unknown, p: string) => T): T[] => {
    const v = opt(o, k);
    return v === null ? [] : list(v, `${path}.${k}`, f);
  };
  const inv = opt(o, 'invalidation');
  const ex = opt(o, 'exit_all');
  return {
    line_qty: decimalOrNull(opt(o, 'line_qty'), `${path}.line_qty`),
    breakeven_price: decimalOrNull(opt(o, 'breakeven_price'), `${path}.breakeven_price`),
    breakeven_price_blank_reason: why(o, 'breakeven_price', path),
    breakeven_basis: strOrNull(opt(o, 'breakeven_basis'), `${path}.breakeven_basis`),
    legs: many('legs', (v, p) => {
      const l = obj(v, p);
      return {
        n: numOrNull(has(l, 'n', p), `${p}.n`) ?? 0,
        price: decimal(has(l, 'price', p), `${p}.price`),
        qty: decimal(has(l, 'qty', p), `${p}.qty`),
        filled: decimal(has(l, 'filled', p), `${p}.filled`),
        state: oneOf(has(l, 'state', p), `${p}.state`, LEG_STATES),
        who: opt(l, 'who') === null ? null : oneOf(opt(l, 'who'), `${p}.who`, LEG_WHO),
        carried: opt(l, 'carried') === true,
        intent_id: strOrNull(opt(l, 'intent_id'), `${p}.intent_id`),
        ended_cause: strOrNull(opt(l, 'ended_cause'), `${p}.ended_cause`),
      };
    }),
    stop_lines: many('stop_lines', (v, p) => {
      const l = obj(v, p);
      return {
        n: numOrNull(has(l, 'n', p), `${p}.n`) ?? 0,
        price: decimal(has(l, 'price', p), `${p}.price`),
        qty: decimal(has(l, 'qty', p), `${p}.qty`),
        floor: decimalOrNull(opt(l, 'floor'), `${p}.floor`),
        state: oneOf(has(l, 'state', p), `${p}.state`, STOP_LINE_STATES),
        sells_now: boolish(opt(l, 'sells_now')),
        selling: boolish(opt(l, 'selling')),
        pnl_at_line: decimalOrNull(opt(l, 'pnl_at_line'), `${p}.pnl_at_line`),
        pnl_at_line_nav_bp: numOrNull(opt(l, 'pnl_at_line_nav_bp'), `${p}.pnl_at_line_nav_bp`),
        pnl_at_line_r_bp: numOrNull(opt(l, 'pnl_at_line_r_bp'), `${p}.pnl_at_line_r_bp`),
      };
    }),
    tp_lines: many('tp_lines', (v, p) => {
      const l = obj(v, p);
      const s = opt(l, 'status');
      const r = opt(l, 'status_reason');
      return {
        n: numOrNull(has(l, 'n', p), `${p}.n`) ?? 0,
        price: decimal(has(l, 'price', p), `${p}.price`),
        qty: decimal(has(l, 'qty', p), `${p}.qty`),
        status: s === null ? null : oneOf(s, `${p}.status`, TP_LINE_STATUSES),
        status_reason:
          r === null
            ? null
            : (() => {
                const ro = obj(r, `${p}.status_reason`);
                const args = opt(ro, 'args');
                return { code: str(has(ro, 'code', `${p}.status_reason`), `${p}.status_reason.code`), args: args && typeof args === 'object' ? (args as Record<string, unknown>) : {} };
              })(),
        intent_id: strOrNull(opt(l, 'intent_id'), `${p}.intent_id`),
        pnl_at_line: decimalOrNull(opt(l, 'pnl_at_line'), `${p}.pnl_at_line`),
        pnl_at_line_nav_bp: numOrNull(opt(l, 'pnl_at_line_nav_bp'), `${p}.pnl_at_line_nav_bp`),
        pnl_at_line_r_bp: numOrNull(opt(l, 'pnl_at_line_r_bp'), `${p}.pnl_at_line_r_bp`),
      };
    }),
    tp_resting: numOrNull(opt(o, 'tp_resting'), `${path}.tp_resting`),
    invalidation:
      inv === null
        ? null
        : (() => {
            const io = obj(inv, `${path}.invalidation`);
            const ip = `${path}.invalidation`;
            const j = opt(io, 'judged');
            return {
              price: decimal(has(io, 'price', ip), `${ip}.price`),
              qty: decimal(has(io, 'qty', ip), `${ip}.qty`),
              judged:
                j === null
                  ? null
                  : (() => {
                      const jo = obj(j, `${ip}.judged`);
                      return { date: str(has(jo, 'date', `${ip}.judged`), `${ip}.judged.date`), price: decimal(has(jo, 'price', `${ip}.judged`), `${ip}.judged.price`), broken: has(jo, 'broken', `${ip}.judged`) === true };
                    })(),
            };
          })(),
    invalidation_blank_reason: why(o, 'invalidation', path),
    exit_all:
      ex === null
        ? null
        : (() => {
            const eo = obj(ex, `${path}.exit_all`);
            const ep = `${path}.exit_all`;
            return {
              stops: pnl3(opt(eo, 'stops'), `${ep}.stops`),
              tps: pnl3(opt(eo, 'tps'), `${ep}.tps`),
              basis: strOrNull(opt(eo, 'basis'), `${ep}.basis`),
              nav: decimalOrNull(opt(eo, 'nav'), `${ep}.nav`),
              r_unit: decimalOrNull(opt(eo, 'r_unit'), `${ep}.r_unit`),
            };
          })(),
    exit_all_blank_reason: why(o, 'exit_all', path),
  };
}
