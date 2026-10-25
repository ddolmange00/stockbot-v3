/**
 * 봇 판단 표(G13 — 판단 층 설계 §14-2, runtime.sqlite 세대 26 `judge_view`) — `ui.runtime_instrument.v1` `judge[]` 의 행 하나 = 한 대상
 * (로트 · 후보 · 진입 요청)의 기계 하나: 상태와 그 인자 · 기억, 마지막 결정(아직 없으면 그 사유), 다른 행이 기다리는 것, 판단한 표의 해시와
 * 시각. 화면은 상태를 사전 말로 옮길 뿐 판정하지 않는다. `gate.freeze` 가 `Frozen` 이면 그 로트의 불타기 동결(감자 · 유증 공시) — '동결' 표시.
 *
 * 마지막 결정 · 기다림(de 9ce649163 · c800a3a93): `last` = 기계가 고른 코드 있는 행(사슬의 기본 행 밖, 없으면 첫 독립 행) — 다른 행을
 * 고를 때까지 남는다. 까닭 `truth` = 그 행의 원자마다 참/거짓/모름(+원인). `waiting` = 지금 상태의 기본 행 밖 행이 참이 아닌 갈래마다
 * 막는 원자들 — **마지막으로 판단한 사건 기준**(같은 틱에 체결가 → 시계 순으로 판단하면 시계의 기다림, 설계상 그렇다). 사다리 행은
 * 다리마다(`state_args.rungs[*]`) 같은 모양의 `last` · `waiting` 을 싣고, 한 번도 판단하지 않은 다리는 둘 다 없다.
 */
import { ContractError, has, jsonObjectOrNull, list, obj, oneOf, opt, str, strOrNull, timeOrNull, type JsonObject } from './guard';

const isRecord = (v: unknown): v is Readonly<Record<string, unknown>> => typeof v === 'object' && v !== null && !Array.isArray(v);

export const JUDGE_TRUTHS = ['T', 'F', 'U'] as const;

/** FIX-1025 H5 — 계획 다리의 현금 예약 범위(러너 C4 규칙: 현재가 − 진입 ATR 이상이면 범위 안). */
export const RESERVE_REACH = ['IN_REACH', 'OUT_OF_REACH'] as const;
export type ReserveReach = (typeof RESERVE_REACH)[number];

/** 원자 하나의 참 · 거짓 · 모름과(있으면) 모름 · 거짓의 원인 코드. */
export interface JudgeAtom {
  atom: string;
  truth: (typeof JUDGE_TRUTHS)[number];
  causes: string[];
}

export interface JudgeLast {
  row: string;
  /** 레지스트리 키의 소유 기계 · 코드. */
  owner: string;
  code: string;
  /** 고른 행의 원자들(서버 객체의 키 순서 그대로). */
  atoms: JudgeAtom[];
  at: string | null;
}

/** 기본 행 밖 행 하나의 갈래 하나가 참이 아닌 까닭 — 막는 원자들(조건을 읽는 순서). */
export interface JudgeWait {
  row: string;
  owner: string;
  /** 코드 없는 행이면 null. */
  code: string | null;
  blocking: JudgeAtom[];
}

/** 사다리 다리 하나(`state_args.rungs[*]`) — 그 다리의 마지막 결정 · 기다림(한 번도 판단하지 않았으면 둘 다 null). */
export interface JudgeRung {
  id: string;
  kind: string | null;
  state: string;
  /** 발동가(서버 10진). */
  trigger: string | null;
  /** 계획 수량(서버 10진). */
  qty: string | null;
  /** 계획 다리 · 본 진입의 현금 예약 범위 — 계획 상태가 아니면 null(러너가 싣지 않음). */
  reach: ReserveReach | null;
  last: JudgeLast | null;
  waiting: JudgeWait[] | null;
}

export interface JudgeRow {
  entity_kind: string;
  entity_id: string;
  account_id: string;
  instrument_id: string;
  machine: string;
  state: string;
  state_args: JsonObject | null;
  memory: JsonObject | null;
  last: JudgeLast | null;
  last_blank_reason: string | null;
  /** 다른 행이 기다리는 것 — 마지막으로 판단한 사건 기준. */
  waiting: JudgeWait[];
  /** 사다리 행의 다리들(다른 기계는 빈 목록). */
  rungs: JudgeRung[];
  /** 사다리 행의 예약 범위 하한 = 마지막 체결가 − 진입 ATR(서버 10진) — 러너가 둘 중 하나를 모르면 null. */
  reach_floor: string | null;
  table_hash: string;
  decided_at: string | null;
}

function parseAtom(atom: string, value: unknown, path: string): JudgeAtom {
  const o = obj(value, path);
  const causes = opt(o, 'causes');
  return {
    atom,
    truth: oneOf(has(o, 'truth', path), `${path}.truth`, JUDGE_TRUTHS),
    causes: causes === undefined || causes === null ? [] : list(causes, `${path}.causes`, (c, p) => str(c, p)),
  };
}

function parseLast(value: unknown, path: string): JudgeLast {
  const l = obj(value, path);
  const truth = obj(has(l, 'truth', path), `${path}.truth`);
  return {
    row: str(has(l, 'row', path), `${path}.row`),
    owner: str(has(l, 'owner', path), `${path}.owner`),
    code: str(has(l, 'code', path), `${path}.code`),
    atoms: Object.entries(truth).map(([atom, v]) => parseAtom(atom, v, `${path}.truth.${atom}`)),
    at: timeOrNull(opt(l, 'at') ?? null, `${path}.at`),
  };
}

function parseWaits(value: unknown, path: string): JudgeWait[] {
  return list(value, path, (w, p) => {
    const o = obj(w, p);
    return {
      row: str(has(o, 'row', p), `${p}.row`),
      owner: str(has(o, 'owner', p), `${p}.owner`),
      code: strOrNull(has(o, 'code', p), `${p}.code`),
      blocking: list(has(o, 'blocking', p), `${p}.blocking`, (b, bp) => {
        const bo = obj(b, bp);
        return parseAtom(str(has(bo, 'atom', bp), `${bp}.atom`), bo, bp);
      }),
    };
  });
}

function parseRungs(args: JsonObject | null, path: string): JudgeRung[] {
  const rungs = args?.rungs;
  if (rungs === undefined || rungs === null) return [];
  if (!Array.isArray(rungs)) throw new ContractError(`${path}.rungs`, '배열', typeof rungs);
  return rungs.map((r, i) => {
    const p = `${path}.rungs[${i}]`;
    const o = obj(r, p);
    const id = o.id;
    const last = opt(o, 'last');
    const waiting = opt(o, 'waiting');
    return {
      id: typeof id === 'string' || typeof id === 'number' ? String(id) : '?',
      kind: typeof o.kind === 'string' ? o.kind : null,
      state: str(has(o, 'state', p), `${p}.state`),
      trigger: typeof o.trigger === 'string' ? o.trigger : null,
      qty: typeof o.qty === 'string' ? o.qty : null,
      reach: o.reserve_reach === undefined || o.reserve_reach === null ? null : oneOf(o.reserve_reach, `${p}.reserve_reach`, RESERVE_REACH),
      last: last === undefined || last === null ? null : parseLast(last, `${p}.last`),
      waiting: waiting === undefined || waiting === null ? null : parseWaits(waiting, `${p}.waiting`),
    };
  });
}

export function parseJudgeRow(value: unknown, path: string): JudgeRow {
  const o = obj(value, path);
  const last = opt(o, 'last');
  const waiting = opt(o, 'waiting');
  const stateArgs = jsonObjectOrNull(opt(o, 'state_args') ?? null, `${path}.state_args`);
  return {
    entity_kind: str(has(o, 'entity_kind', path), `${path}.entity_kind`),
    entity_id: str(has(o, 'entity_id', path), `${path}.entity_id`),
    account_id: str(has(o, 'account_id', path), `${path}.account_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    machine: str(has(o, 'machine', path), `${path}.machine`),
    state: str(has(o, 'state', path), `${path}.state`),
    state_args: stateArgs,
    memory: jsonObjectOrNull(opt(o, 'memory') ?? null, `${path}.memory`),
    last: last === null || last === undefined ? null : parseLast(last, `${path}.last`),
    last_blank_reason: strOrNull(opt(o, 'last_blank_reason') ?? null, `${path}.last_blank_reason`),
    waiting: waiting === null || waiting === undefined ? [] : parseWaits(waiting, `${path}.waiting`),
    rungs: parseRungs(stateArgs, `${path}.state_args`),
    reach_floor: strOrNull(stateArgs?.reach_floor ?? null, `${path}.state_args.reach_floor`),
    table_hash: str(has(o, 'table_hash', path), `${path}.table_hash`),
    decided_at: timeOrNull(opt(o, 'decided_at') ?? null, `${path}.decided_at`),
  };
}

/** 한 대상의 기계 순서 — 관리 → 청산 · 무효화 → 존 → 사다리 → 연장 세션 → 동결, 그 밖은 이름순. */
export const MACHINE_ORDER = ['pm', 'pm.tp1', 'exit', 'invalid', 'zone.support', 'zone.resist', 'zone.add', 'ladder', 'ladder.rearm', 'extended', 'gate.freeze'];

export interface JudgeGroup {
  key: string;
  entity_kind: string;
  entity_id: string;
  account_id: string;
  rows: JudgeRow[];
}

/** 대상마다 묶고 기계 순서로 줄 세운다(서버 순서 = 대상 종류 · id · 기계). */
export function groupJudge(rows: readonly JudgeRow[]): JudgeGroup[] {
  const groups = new Map<string, JudgeGroup>();
  for (const r of rows) {
    const key = `${r.entity_kind}:${r.entity_id}`;
    const g = groups.get(key) ?? { key, entity_kind: r.entity_kind, entity_id: r.entity_id, account_id: r.account_id, rows: [] };
    g.rows.push(r);
    groups.set(key, g);
  }
  const rank = (m: string) => {
    const i = MACHINE_ORDER.indexOf(m);
    return i < 0 ? MACHINE_ORDER.length : i;
  };
  for (const g of groups.values()) g.rows.sort((a, b) => rank(a.machine) - rank(b.machine) || a.machine.localeCompare(b.machine));
  return [...groups.values()];
}

export interface JudgeFreeze {
  filing: string | null;
  receipt_date: string | null;
  title: string | null;
  category: string | null;
  severity: number | null;
  source: string | null;
}

/** 이 대상의 불타기 동결(`gate.freeze` = `Frozen`)과 그 공시 — 동결이 아니면 null. */
export function freezeOf(rows: readonly JudgeRow[]): JudgeFreeze | null {
  const r = rows.find((x) => x.machine === 'gate.freeze');
  if (!r || r.state !== 'Frozen') return null;
  const a: JsonObject = r.state_args ?? {};
  const s = (k: string) => (typeof a[k] === 'string' ? (a[k] as string) : null);
  return { filing: s('filing'), receipt_date: s('receipt_date'), title: s('title'), category: s('category'), severity: typeof a.severity === 'number' ? a.severity : null, source: s('source') };
}

/** 사다리 행의 다리 상태별 개수(`state_args.rungs[].state`, 사다리 표의 철자) — 다리가 없으면 빈 목록. 순서 = 처음 나온 순. */
export function rungCounts(row: JudgeRow): { state: string; count: number }[] {
  const rungs = row.state_args?.rungs;
  if (!Array.isArray(rungs)) return [];
  const out: { state: string; count: number }[] = [];
  for (const rung of rungs) {
    const state = isRecord(rung) && typeof rung.state === 'string' ? rung.state : '?';
    const hit = out.find((x) => x.state === state);
    if (hit) hit.count += 1;
    else out.push({ state, count: 1 });
  }
  return out;
}

/** 공시를 읽은 곳의 말(러너 `LotFreeze.source`). */
export function freezeSourceWord(source: string | null): string {
  if (source === 'dart_list_poll') return '전자공시 목록 수집';
  return source ? '공시 스냅샷' : '출처 기록 없음';
}

