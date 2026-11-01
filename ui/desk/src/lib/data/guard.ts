/**
 * 조회 모델 가드 공통 부품 — §14·§15 가드(contracts.ts · briefing.ts)가 같이 쓴다.
 *
 * - 값을 모르면 백엔드가 `null` + 같은 객체의 `blank_reason` 을 보낸다. 가드는 null 을 0·false·빈 문자열로 바꾸지 않는다.
 * - 시각은 전부 RFC3339 UTC(또는 null + 사유). 날짜만 있는 값은 "YYYY-MM-DD".
 * - 실패는 `ContractError`(경로·기대·실제)로 던진다. 호출자는 이를 "계약 불일치" 오류 상태로 그린다.
 */

import { normalizeReasons } from './reason';

export class ContractError extends Error {
  readonly path: string;
  readonly expected: string;
  readonly got: string;

  constructor(path: string, expected: string, got: string) {
    super(`${path}: ${expected} 기대, ${got} 받음`);
    this.name = 'ContractError';
    this.path = path;
    this.expected = expected;
    this.got = got;
  }
}

function describe(value: unknown): string {
  if (value === null) return 'null';
  if (Array.isArray(value)) return '배열';
  if (typeof value === 'string') return value.length > 24 ? `문자열 "${value.slice(0, 24)}…"` : `문자열 "${value}"`;
  if (typeof value === 'number') return Number.isFinite(value) ? `숫자 ${value}` : '비유한 숫자';
  if (value === undefined) return '없음';
  return typeof value;
}

export function fail(path: string, expected: string, value: unknown): never {
  throw new ContractError(path, expected, describe(value));
}

export type Obj = Record<string, unknown>;

export function obj(value: unknown, path: string): Obj {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) fail(path, '객체', value);
  return value as Obj;
}

/** 키가 반드시 있어야 하는 필드(값은 null 일 수 있다). */
export function has(o: Obj, key: string, path: string): unknown {
  if (!Object.prototype.hasOwnProperty.call(o, key)) fail(`${path}.${key}`, '필드', undefined);
  return o[key];
}

/** 계약이 이름만 적고 없을 수도 있다고 둔 필드 — 없으면 null. */
export function opt(o: Obj, key: string): unknown {
  return Object.prototype.hasOwnProperty.call(o, key) ? o[key] : null;
}

export function str(value: unknown, path: string): string {
  if (typeof value !== 'string') fail(path, '문자열', value);
  return value;
}

export function strOrNull(value: unknown, path: string): string | null {
  if (value === null) return null;
  return str(value, path);
}

export function num(value: unknown, path: string): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) fail(path, '유한 숫자', value);
  return value;
}

export function numOrNull(value: unknown, path: string): number | null {
  if (value === null) return null;
  return num(value, path);
}

export function boolOrNull(value: unknown, path: string): boolean | null {
  if (value === null) return null;
  if (typeof value !== 'boolean') fail(path, '불리언 또는 null', value);
  return value;
}

export function arr(value: unknown, path: string): unknown[] {
  if (!Array.isArray(value)) fail(path, '배열', value);
  return value;
}

export function oneOf<T extends string>(value: unknown, path: string, allowed: readonly T[]): T {
  if (typeof value !== 'string' || !(allowed as readonly string[]).includes(value)) {
    fail(path, allowed.join('|'), value);
  }
  return value as T;
}

export function oneOfOrNull<T extends string>(value: unknown, path: string, allowed: readonly T[]): T | null {
  if (value === null) return null;
  return oneOf(value, path, allowed);
}

/** 시각 필드는 전부 RFC3339 UTC(`Z` 또는 `±00:00`) 또는 null + 사유. */
const RFC3339_UTC = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]00:00)$/;
const DATE_ONLY = /^\d{4}-\d{2}-\d{2}$/;

export function time(value: unknown, path: string): string {
  const s = str(value, path);
  if (!RFC3339_UTC.test(s) || Number.isNaN(Date.parse(s))) fail(path, 'RFC3339 UTC 시각', value);
  return s;
}

export function timeOrNull(value: unknown, path: string): string | null {
  if (value === null) return null;
  return time(value, path);
}

/** 날짜만 있는 값 — 달력에 있는 "YYYY-MM-DD". */
export function date(value: unknown, path: string): string {
  const s = str(value, path);
  const ms = Date.parse(`${s}T00:00:00Z`);
  if (!DATE_ONLY.test(s) || Number.isNaN(ms) || new Date(ms).toISOString().slice(0, 10) !== s) {
    fail(path, 'YYYY-MM-DD 날짜', value);
  }
  return s;
}

export function dateOrNull(value: unknown, path: string): string | null {
  if (value === null) return null;
  return date(value, path);
}

export function intOrNull(value: unknown, path: string): number | null {
  if (value === null) return null;
  const n = num(value, path);
  if (!Number.isInteger(n) || n < 0) fail(path, '0 이상 정수 또는 null', value);
  return n;
}

/** 부호 있는 정수 또는 null — 손실 쪽으로 음수가 되는 값(R 배수 bp · 베타 조정 노출 bp 등, 11-02: 손실 lot 의 R 배수가 시나리오 보드 전체를 깨뜨림). */
export function signedIntOrNull(value: unknown, path: string): number | null {
  if (value === null) return null;
  const n = num(value, path);
  if (!Number.isInteger(n)) fail(path, '정수 또는 null', value);
  return n;
}

/** 형식 미정 값(숫자로도 문자열로도 오는 지표 값 등) — 원문 그대로 통과, 화면은 원문으로만 그린다. */
export type Scalar = string | number | boolean | null;

export function scalar(value: unknown, path: string): Scalar {
  if (value === null || typeof value === 'string' || typeof value === 'boolean') return value;
  if (typeof value === 'number' && Number.isFinite(value)) return value;
  fail(path, '문자열·숫자·불리언 또는 null', value);
}

/** 형식 미정 객체(하위 구조가 계약에 없음) — JSON 그대로 두고 화면은 원문 JSON 으로만 그린다. */
export type JsonObject = Readonly<Record<string, unknown>>;

export function jsonObjectOrNull(value: unknown, path: string): JsonObject | null {
  if (value === null) return null;
  return obj(value, path);
}

/** 객체에 `blank_reason` 이 있으면 문자열|null 로 읽는다(모르는 값의 사유는 같은 객체에). */
export function blankReasonOptional(o: Obj, path: string): string | null {
  if (!Object.prototype.hasOwnProperty.call(o, 'blank_reason')) return null;
  return strOrNull(o.blank_reason, `${path}.blank_reason`);
}

/** 계약이 필드 목록에 `blank_reason` 을 적은 객체는 키가 반드시 있어야 한다. */
export function blankReasonRequired(o: Obj, path: string): string | null {
  return strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`);
}

export function nullableObj<T>(value: unknown, path: string, parse: (o: Obj, path: string) => T): T | null {
  if (value === null) return null;
  return parse(obj(value, path), path);
}

export function list<T>(value: unknown, path: string, parse: (item: unknown, path: string) => T): T[] {
  return arr(value, path).map((item, i) => parse(item, `${path}[${i}]`));
}

/**
 * 행 결함 — 생산자 행을 그대로 넘기는 목록에서 한 행이 계약에 맞지 않으면 그 행만 빼고 사유를 남긴다(§15 검수 반영 —
 * 행 단위 결함이 모델 전체 거부가 되지 않게). 화면은 "형식 결함 행 〈n〉건"과 사유 원문을 보인다.
 */
export interface RowDefect {
  /** 목록 경로(예: `$.data.rows`). */
  list: string;
  index: number;
  /** 읽을 수 있으면 그 행의 id(없으면 null). */
  id: string | null;
  /** 계약 불일치 원문(경로·기대·실제). */
  reason: string;
}

/**
 * 행마다 따로 검사한다 — 행 가드의 계약 불일치만 행 결함으로 `sink` 에 모으고(그 밖의 예외는 그대로 던짐), 통과한 행만 돌려준다.
 * 목록 자체가 배열이 아니면 모델 오류(행 문제가 아니다).
 */
export function lenientList<T>(
  value: unknown,
  path: string,
  parse: (item: unknown, path: string) => T,
  sink: RowDefect[],
  idOf: (item: unknown) => string | null = () => null,
): T[] {
  const rows: T[] = [];
  arr(value, path).forEach((item, i) => {
    try {
      rows.push(parse(item, `${path}[${i}]`));
    } catch (e) {
      if (!(e instanceof ContractError)) throw e;
      const defect = { list: path, index: i, id: idOf(item), reason: e.message };
      sink.push(defect);
      // 사용자 화면에는 결함 행 사유(경로 · 코드)를 그리지 않는다(FIX-1025 E13) — 개발자 콘솔에만 남긴다.
      console.warn('[desk] 계약에 맞지 않아 뺀 행', defect);
    }
  });
  return rows;
}

/**
 * 서버가 응답 1MB 상한으로 자른 목록(§15 검수 반영) — 목록을 담은 객체에 `<키>_truncated: true` · `<키>_total_count`(자르기 전 길이)가
 * 붙는다. 화면은 "전체 〈n〉 중 〈m〉 — 응답 상한으로 잘림"을 보인다(소리 없이 줄지 않게).
 */
export interface ListCut {
  list: string;
  total_count: number | null;
  shown: number;
}

export function listCut(parent: Obj, key: string, path: string, shown: number, sink: ListCut[]): void {
  const cut = Object.prototype.hasOwnProperty.call(parent, `${key}_truncated`) ? parent[`${key}_truncated`] : undefined;
  if (cut === undefined || cut === null || cut === false) return;
  if (cut !== true) fail(`${path}.${key}_truncated`, 'true · false · null', cut);
  const total = parent[`${key}_total_count`];
  sink.push({ list: `${path}.${key}`, total_count: typeof total === 'number' && Number.isInteger(total) && total >= 0 ? total : null, shown });
}

/**
 * 서버가 진입선 근접으로 거른 목록(정민님 2026-10-22, `surface_http/runtime/focus.rs`) — 주문 진행 중이거나 러너 HOT 수요가
 * 진입선 1 ATR 안으로 둔 행만 싣고, 나머지는 사유별 개수만 `<키>_focus`(또는 `focus`)로 보낸다. 화면은 "전체 〈n〉 중 〈m〉 —
 * 1 ATR 밖 〈k〉 · …"을 보인다(거른 목록을 전부로 보이지 않게). `applied: false` = 거르지 못함(그 까닭 `blank_reason`, 행 전부 게시).
 */
export interface ListFocus {
  applied: boolean;
  rule: string | null;
  total_count: number;
  shown_count: number;
  hidden_count: number;
  by_reason: { code: string; text: string; count: number }[];
  blank_reason: string | null;
}

export function listFocus(value: unknown, path: string): ListFocus | null {
  if (value === undefined || value === null) return null;
  const o = obj(value, path);
  const count = (key: string): number => {
    const v = has(o, key, path);
    if (typeof v !== 'number' || !Number.isInteger(v) || v < 0) fail(`${path}.${key}`, '0 이상 정수', v);
    return v;
  };
  const applied = has(o, 'applied', path);
  if (typeof applied !== 'boolean') fail(`${path}.applied`, 'true · false', applied);
  return {
    applied,
    rule: strOrNull(opt(o, 'rule') ?? null, `${path}.rule`),
    total_count: count('total_count'),
    shown_count: count('shown_count'),
    hidden_count: count('hidden_count'),
    by_reason: arr(has(o, 'by_reason', path), `${path}.by_reason`).map((item, i) => {
      const r = obj(item, `${path}.by_reason[${i}]`);
      const n = has(r, 'count', `${path}.by_reason[${i}]`);
      if (typeof n !== 'number' || !Number.isInteger(n) || n < 0) fail(`${path}.by_reason[${i}].count`, '0 이상 정수', n);
      return { code: str(has(r, 'code', `${path}.by_reason[${i}]`), `${path}.by_reason[${i}].code`), text: str(has(r, 'text', `${path}.by_reason[${i}]`), `${path}.by_reason[${i}].text`), count: n };
    }),
    blank_reason: strOrNull(opt(o, 'blank_reason') ?? null, `${path}.blank_reason`),
  };
}

/** 거른 목록 한 줄 — "전체 1,729 중 41 — 1 ATR 밖 1,500 · ATR 없음 188"(거르지 못했으면 그 까닭). */
export function focusLine(focus: ListFocus | null | undefined): string | null {
  if (focus === null || focus === undefined) return null;
  if (!focus.applied) return focus.blank_reason ? `진입선 근접 거르기 못함 — ${focus.blank_reason}` : null;
  if (focus.hidden_count === 0) return null;
  const f = (n: number) => n.toLocaleString('ko-KR');
  const parts = focus.by_reason.map((r) => `${r.text} ${f(r.count)}`).join(' · ');
  return `전체 ${f(focus.total_count)} 중 진입선 근접·주문 중 ${f(focus.shown_count)}만 표시 — ${parts}`;
}

/** 결함 행의 id 를 읽어 본다(객체의 `id`·`symbol`·`code` 가 문자열·숫자일 때만). */
export function looseId(key: string): (item: unknown) => string | null {
  return (item) => {
    if (typeof item !== 'object' || item === null || Array.isArray(item)) return null;
    const v = (item as Obj)[key];
    return typeof v === 'string' ? v : typeof v === 'number' && Number.isFinite(v) ? String(v) : null;
  };
}

export function idString(value: unknown, path: string): string {
  if (typeof value === 'string') return value;
  if (typeof value === 'number' && Number.isFinite(value)) return String(value);
  fail(path, '문자열 또는 숫자 id', value);
}

export function countOrNull(value: unknown, path: string): number | null {
  if (value === null) return null;
  if (Array.isArray(value)) return value.length;
  const n = num(value, path);
  if (!Number.isInteger(n) || n < 0) fail(path, '0 이상 정수 또는 목록', value);
  return n;
}

// ─────────────────────────────── 공통 봉투 ───────────────────────────────

export const SOURCE_FILE_STATUSES = ['OK', 'MISSING', 'UNREADABLE', 'STALE'] as const;
export type SourceFileStatus = (typeof SOURCE_FILE_STATUSES)[number];

export interface SourceFile {
  name: string;
  path: string;
  mtime: string | null;
  status: SourceFileStatus;
  blank_reason: string | null;
}

export interface Source {
  /** 전환기 값은 `LEGACY_IMPORT`. 어휘가 닫혀 있지 않아 원문으로만 표시한다. */
  kind: string;
  files: SourceFile[];
}

export interface Envelope<S extends string, D> {
  schema: S;
  snapshot_id: string;
  generated_at: string;
  source: Source;
  data: D;
}

export const SNAPSHOT_ID = /^[0-9a-f]{16}$/;

function parseSource(value: unknown, path: string): Source {
  const o = obj(value, path);
  const files = list(has(o, 'files', path), `${path}.files`, (f, p) => {
    const fo = obj(f, p);
    return {
      name: str(has(fo, 'name', p), `${p}.name`),
      path: str(has(fo, 'path', p), `${p}.path`),
      mtime: timeOrNull(has(fo, 'mtime', p), `${p}.mtime`),
      status: oneOf(has(fo, 'status', p), `${p}.status`, SOURCE_FILE_STATUSES),
      blank_reason: blankReasonRequired(fo, p),
    };
  });
  return { kind: str(has(o, 'kind', path), `${path}.kind`), files };
}

export function parseEnvelope<S extends string, D>(
  raw: unknown,
  schema: S,
  parseData: (data: unknown, path: string) => D,
): Envelope<S, D> {
  // SB-52: 사유 키의 {code, text, …} 객체를 문장으로(source.files 포함) — 가드는 그대로 문자열을 읽는다(reason.ts).
  const o = obj(normalizeReasons(raw), '$');
  const got = has(o, 'schema', '$');
  if (got !== schema) fail('$.schema', `"${schema}"`, got);
  const snapshot = str(has(o, 'snapshot_id', '$'), '$.snapshot_id');
  if (!SNAPSHOT_ID.test(snapshot)) fail('$.snapshot_id', '16자리 소문자 hex', snapshot);
  return {
    schema,
    snapshot_id: snapshot,
    generated_at: time(has(o, 'generated_at', '$'), '$.generated_at'),
    source: parseSource(has(o, 'source', '$'), '$.source'),
    data: parseData(has(o, 'data', '$'), '$.data'),
  };
}
