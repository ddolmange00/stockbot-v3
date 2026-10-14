/**
 * 봇 판단 표(G13 — 판단 층 설계 §14-2, runtime.sqlite 세대 26 `judge_view`) — `ui.runtime_instrument.v1` `judge[]` 의 행 하나 = 한 대상
 * (로트 · 후보 · 진입 요청)의 기계 하나: 상태와 그 인자 · 기억, 마지막 결정(아직 비어 있으면 그 사유), 다른 행이 기다리는 것, 판단한 표의 해시와
 * 시각. 화면은 상태를 사전 말로 옮길 뿐 판정하지 않는다. `gate.freeze` 가 `Frozen` 이면 그 로트의 불타기 동결(감자 · 유증 공시) — '동결' 표시.
 */
import { has, jsonObjectOrNull, obj, opt, str, strOrNull, timeOrNull, type JsonObject } from './guard';

const isRecord = (v: unknown): v is Readonly<Record<string, unknown>> => typeof v === 'object' && v !== null && !Array.isArray(v);

export interface JudgeLast {
  row: string;
  /** 레지스트리 키의 소유 기계 · 코드. */
  owner: string;
  code: string;
  /** 고른 까닭(원자 참/거짓/모름 · 매개변수와 그 좌표) — 원문 객체. */
  truth: unknown;
  at: string | null;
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
  /** 다른 행이 기다리는 것(`[{row, owner, code, blocking:[{atom, truth, cause?}]}]`) — 원문. */
  waiting: unknown[];
  table_hash: string;
  decided_at: string | null;
}

export function parseJudgeRow(value: unknown, path: string): JudgeRow {
  const o = obj(value, path);
  const last = opt(o, 'last');
  const waiting = opt(o, 'waiting');
  return {
    entity_kind: str(has(o, 'entity_kind', path), `${path}.entity_kind`),
    entity_id: str(has(o, 'entity_id', path), `${path}.entity_id`),
    account_id: str(has(o, 'account_id', path), `${path}.account_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    machine: str(has(o, 'machine', path), `${path}.machine`),
    state: str(has(o, 'state', path), `${path}.state`),
    state_args: jsonObjectOrNull(opt(o, 'state_args') ?? null, `${path}.state_args`),
    memory: jsonObjectOrNull(opt(o, 'memory') ?? null, `${path}.memory`),
    last:
      last === null || last === undefined
        ? null
        : (() => {
            const l = obj(last, `${path}.last`);
            const p = `${path}.last`;
            return {
              row: str(has(l, 'row', p), `${p}.row`),
              owner: str(has(l, 'owner', p), `${p}.owner`),
              code: str(has(l, 'code', p), `${p}.code`),
              truth: has(l, 'truth', p),
              at: timeOrNull(opt(l, 'at') ?? null, `${p}.at`),
            };
          })(),
    last_blank_reason: strOrNull(opt(o, 'last_blank_reason') ?? null, `${path}.last_blank_reason`),
    waiting: Array.isArray(waiting) ? waiting : [],
    table_hash: str(has(o, 'table_hash', path), `${path}.table_hash`),
    decided_at: timeOrNull(opt(o, 'decided_at') ?? null, `${path}.decided_at`),
  };
}

/** 한 대상의 기계 순서 — 관리 → 청산 · 무효화 → 존 → 사다리 → 연장 세션 → 동결, 그 밖은 이름순. */
export const MACHINE_ORDER = ['pm', 'exit', 'invalid', 'zone.support', 'zone.resist', 'zone.add', 'zone.tp', 'ladder', 'ladder.rearm', 'extended', 'gate.freeze'];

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

