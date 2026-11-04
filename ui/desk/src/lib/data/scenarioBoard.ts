/**
 * `ui.scenario_board.v1` — DESK-1018 §3.6 C7: 시장 하나의 열린 시나리오와 열린 로트 전부를 한 번에(러너 진실 `runtime.sqlite`).
 * 생산자 = `stock-surface` `GET /api/v1/runtime/scenario-board?market=KR|US`(요청 때 판독 — `surface_http/runtime/scenario_board.rs`).
 *
 * 규칙
 * - 가격 · 상태 · 거리 · 만료는 서버 값 그대로. 화면은 한 줄 가격 사다리에 놓을 뿐이고 조건 판정 · 등급을 만들지 않는다.
 * - 값이 없으면 null + `<칸>_blank_reason`. 다음 조건 한 줄은 생산자가 없어 서버 `gaps` 에만 있다(화면에 없음).
 * - 로트의 TP1 guard(절반 손절선 · 수량)와 TP1 · TP2 선은 보유 행(position_row)과 같은 모양(runtime.ts parseTp1Guard · parseTpLines).
 * - 아직 체결 전인 로트(`held = false`)는 진입 지정가까지의 거리(`entry_distance` — 서버가 러너 후보 거리와 같은 식으로 잰 bp)를 싣는다.
 *   보유 로트 · 옛 서버는 null(사유는 `entry_distance_blank_reason`). `?rows=LOT` = 로트만(자동매매 보유 표).
 */
import { boolOrNull, type Envelope, has, intOrNull, list, listCut, type ListCut, listFocus, type ListFocus, num, obj, type Obj, oneOf, opt, parseEnvelope, signedIntOrNull, str, strOrNull, timeOrNull } from './guard';
import { decimal, decimalOrNull, parseTp1Guard, parseTpLines, parseZoneBand, type Tp1Guard, type TpLines, type ZoneBand } from './runtime';
import { parseDistance, parseMark, type DistanceBlock, type MarkBlock } from './valuation';

export const SCENARIO_BOARD_SCHEMA = 'ui.scenario_board.v1';

const MARKETS = ['KR', 'US'] as const;

/** 한 줄의 가격 — E · X · H · 목표(후보) / 평단 · X · 걸린 손절 · 최초 손절(로트). */
export interface BoardLevels {
  e: string | null;
  x: string | null;
  h: string | null;
  target: string | null;
  h_initial: string | null;
  /**
   * 로트만 — 첫 체결이 무효선을 옮기기 전의 시나리오 X(`reanchor_x`: min(X, 첫 체결 평단 − 진입 일봉 ATR)). 러너가 종가로 판정하는 선은 `x`,
   * 이 값은 진입 여유(X − H)에만 쓴다. 옮기지 않았으면 null(사유 = `why.x_scenario`) · 옛 서버 null.
   */
  x_scenario: string | null;
  /** 칸 → 서버 사유(값이 없는 칸만). */
  why: Readonly<Record<string, string>>;
}

/**
 * 로트의 사다리 다리 한 칸. `state` 이하(OVERHAUL-1103 O-24)는 러너 관리 기록과 러너 재무장 규칙(`leg_rearms`)으로 서버가 읽은 그 다리의 결말 —
 * PLANNED(대기) · WORKING(걸림) · CANCELLING · FILLED · CARRIED(당일 주문 만료, `rearm_at` 세션에 다시 걺) · ENDED(`ended_cause`) ·
 * WITHDRAWN_BELOW_STOP · DISCARDED. 옛 서버는 null(사유 없음 — `why` 비어 있음).
 */
export interface BoardLeg {
  kind: string;
  price: string;
  qty: string;
  status: string;
  generation: number;
  id: string | null;
  filled: string | null;
  state: string | null;
  intent_id: string | null;
  order_state: string | null;
  sent_on: string | null;
  ended_at: string | null;
  /** 끝난 까닭 — 사유 사전 코드(취소 요청 · 주문 전 검사 거부 코드). */
  ended_cause: string | null;
  rearm_at: string | null;
  /** 칸 → 서버 사유(값이 없는 칸만). */
  why: Readonly<Record<string, string>>;
}

interface BoardCommon {
  id: string;
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  strategy_id: string | null;
  state: string | null;
  levels: BoardLevels;
  current: MarkBlock | null;
}

export interface BoardCandidate extends BoardCommon {
  kind: 'CANDIDATE';
  structural_scope: string | null;
  distance: DistanceBlock | null;
  wait_label: string | null;
  expiry_at: string | null;
  last_why_not: string | null;
}

export interface BoardLot extends BoardCommon {
  kind: 'LOT';
  account_id: string;
  held: boolean | null;
  qty: string | null;
  unrealized_net: string | null;
  r_multiple_bp: number | null;
  zone: { support: ZoneBand | null; watch: ZoneBand | null; touched: boolean | null; rev: number | null } | null;
  zone_blank_reason: string | null;
  legs: BoardLeg[];
  /** 체결 전 로트의 진입 지정가까지 거리(서버 bp — 지정가 − 기준가, 기준가 대비). 보유 로트 · 옛 서버 = null. */
  entry_distance: { price: string; distance_bp: number; basis: string | null } | null;
  entry_distance_blank_reason: string | null;
  tp1_guard: Tp1Guard | null;
  tp1_guard_blank_reason: string | null;
  tp_lines: TpLines | null;
  tp_lines_blank_reason: string | null;
}

export type BoardRow = BoardCandidate | BoardLot;

export interface ScenarioBoardData {
  market: 'KR' | 'US';
  rows: BoardRow[];
  lot_count: number;
  candidate_count: number;
  /** 진입선 근접으로 거른 후보 줄 — `rows` 의 후보는 그만큼, 나머지는 사유별 개수(옛 서버는 없음). `candidate_count` 는 전체. */
  candidate_focus?: ListFocus;
  /** 응답 1MB 상한으로 `rows` 가 잘렸으면 그 표시(없으면 없음). */
  rows_cut?: ListCut;
  order: string;
  gaps: { field: string; reason: string }[];
  row_defects: { table: string; key: string; reason: string }[];
  blank_reason: string | null;
}

export type ScenarioBoardEnvelope = Envelope<typeof SCENARIO_BOARD_SCHEMA, ScenarioBoardData>;

function levels(value: unknown, path: string): BoardLevels {
  const o = obj(value, path);
  const why: Record<string, string> = {};
  for (const [k, v] of Object.entries(o)) {
    if (k.endsWith('_blank_reason') && typeof v === 'string') why[k.slice(0, -'_blank_reason'.length)] = v;
  }
  const price = (key: string) => decimalOrNull(opt(o, key) ?? null, `${path}.${key}`);
  return { e: price('e'), x: price('x'), h: price('h'), target: price('target'), h_initial: price('h_initial'), x_scenario: price('x_scenario'), why };
}

function common(o: Obj, path: string): BoardCommon {
  return {
    id: str(has(o, 'id', path), `${path}.id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    strategy_id: strOrNull(has(o, 'strategy_id', path), `${path}.strategy_id`),
    state: strOrNull(has(o, 'state', path), `${path}.state`),
    levels: levels(has(o, 'levels', path), `${path}.levels`),
    current: parseMark(has(o, 'current', path), `${path}.current`),
  };
}

function row(value: unknown, path: string): BoardRow {
  const o = obj(value, path);
  const kind = oneOf(has(o, 'kind', path), `${path}.kind`, ['CANDIDATE', 'LOT'] as const);
  if (kind === 'CANDIDATE') {
    return {
      ...common(o, path),
      kind,
      structural_scope: strOrNull(has(o, 'structural_scope', path), `${path}.structural_scope`),
      distance: parseDistance(has(o, 'distance', path), `${path}.distance`),
      wait_label: strOrNull(has(o, 'wait_label', path), `${path}.wait_label`),
      expiry_at: timeOrNull(has(o, 'expiry_at', path), `${path}.expiry_at`),
      last_why_not: strOrNull(has(o, 'last_why_not', path), `${path}.last_why_not`),
    };
  }
  const val = obj(has(o, 'valuation', path), `${path}.valuation`);
  const zone = has(o, 'zone', path);
  const zp = `${path}.zone`;
  return {
    ...common(o, path),
    kind,
    account_id: str(has(o, 'account_id', path), `${path}.account_id`),
    held: boolOrNull(has(o, 'held', path), `${path}.held`),
    qty: decimalOrNull(has(o, 'qty', path), `${path}.qty`),
    unrealized_net: decimalOrNull(opt(val, 'unrealized_net') ?? null, `${path}.valuation.unrealized_net`),
    r_multiple_bp: signedIntOrNull(opt(val, 'r_multiple_bp') ?? null, `${path}.valuation.r_multiple_bp`),
    zone:
      zone === null
        ? null
        : (() => {
            const z = obj(zone, zp);
            return {
              support: parseZoneBand(opt(z, 'support') ?? null, `${zp}.support`),
              watch: parseZoneBand(opt(z, 'watch') ?? null, `${zp}.watch`),
              touched: boolOrNull(opt(z, 'touched') ?? null, `${zp}.touched`),
              rev: intOrNull(opt(z, 'rev') ?? null, `${zp}.rev`),
            };
          })(),
    zone_blank_reason: strOrNull(opt(o, 'zone_blank_reason') ?? null, `${path}.zone_blank_reason`),
    legs: list(has(o, 'legs', path), `${path}.legs`, (v, p) => {
      const l = obj(v, p);
      const why: Record<string, string> = {};
      for (const [k, w] of Object.entries(l)) {
        if (k.endsWith('_blank_reason') && typeof w === 'string') why[k.slice(0, -'_blank_reason'.length)] = w;
      }
      const s = (key: string) => strOrNull(opt(l, key) ?? null, `${p}.${key}`);
      return {
        kind: str(has(l, 'kind', p), `${p}.kind`),
        price: decimal(has(l, 'price', p), `${p}.price`),
        qty: decimal(has(l, 'qty', p), `${p}.qty`),
        status: str(has(l, 'status', p), `${p}.status`),
        generation: num(has(l, 'generation', p), `${p}.generation`),
        id: s('id'),
        filled: decimalOrNull(opt(l, 'filled') ?? null, `${p}.filled`),
        state: s('state'),
        intent_id: s('intent_id'),
        order_state: s('order_state'),
        sent_on: s('sent_on'),
        ended_at: timeOrNull(opt(l, 'ended_at') ?? null, `${p}.ended_at`),
        ended_cause: s('ended_cause'),
        rearm_at: timeOrNull(opt(l, 'rearm_at') ?? null, `${p}.rearm_at`),
        why,
      };
    }),
    entry_distance: (() => {
      const v = opt(o, 'entry_distance') ?? null;
      if (v === null) return null;
      const ep = `${path}.entry_distance`;
      const d = obj(v, ep);
      return {
        price: decimal(has(d, 'price', ep), `${ep}.price`),
        distance_bp: num(has(d, 'distance_bp', ep), `${ep}.distance_bp`),
        basis: strOrNull(opt(d, 'basis') ?? null, `${ep}.basis`),
      };
    })(),
    entry_distance_blank_reason: strOrNull(opt(o, 'entry_distance_blank_reason') ?? null, `${path}.entry_distance_blank_reason`),
    tp1_guard: parseTp1Guard(opt(o, 'tp1_guard'), `${path}.tp1_guard`),
    tp1_guard_blank_reason: strOrNull(opt(o, 'tp1_guard_blank_reason') ?? null, `${path}.tp1_guard_blank_reason`),
    tp_lines: parseTpLines(opt(o, 'tp_lines'), `${path}.tp_lines`),
    tp_lines_blank_reason: strOrNull(opt(o, 'tp_lines_blank_reason') ?? null, `${path}.tp_lines_blank_reason`),
  };
}

export function parseScenarioBoard(raw: unknown): ScenarioBoardEnvelope {
  return parseEnvelope(raw, SCENARIO_BOARD_SCHEMA, (value, path) => {
    const o = obj(value, path);
    const rows = list(has(o, 'rows', path), `${path}.rows`, row);
    const cuts: ListCut[] = [];
    listCut(o, 'rows', path, rows.length, cuts);
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
      rows,
      lot_count: num(has(o, 'lot_count', path), `${path}.lot_count`),
      candidate_count: num(has(o, 'candidate_count', path), `${path}.candidate_count`),
      candidate_focus: listFocus(opt(o, 'candidate_focus'), `${path}.candidate_focus`) ?? undefined,
      rows_cut: cuts[0],
      order: str(has(o, 'order', path), `${path}.order`),
      gaps: list(has(o, 'gaps', path), `${path}.gaps`, (v, p) => {
        const g = obj(v, p);
        return { field: str(has(g, 'field', p), `${p}.field`), reason: str(has(g, 'reason', p), `${p}.reason`) };
      }),
      row_defects: list(has(o, 'row_defects', path), `${path}.row_defects`, (v, p) => {
        const r = obj(v, p);
        return { table: str(has(r, 'table', p), `${p}.table`), key: str(has(r, 'key', p), `${p}.key`), reason: str(has(r, 'reason', p), `${p}.reason`) };
      }),
      blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
    };
  });
}
