/**
 * plan/UI.md §14 조회 모델 v1 — 타입과 런타임 가드.
 *
 * 규칙
 * - 가드는 §14 에 적힌 필드만 통과시키고, 모르는 필드는 버린다(화면이 계약 밖 값을 그리지 않게).
 * - 값을 모르면 백엔드가 `null` + 같은 객체의 `blank_reason` 을 보낸다. 가드는 null 을 0·false·빈 문자열로 바꾸지 않는다.
 * - §14 가 형식을 정하지 않은 필드(아래 "형식 미정")는 문자열·숫자를 그대로 통과시키고 화면은 원문으로만 그린다.
 * - 시각은 전부 RFC3339 UTC(또는 null + 사유). 날짜만 있는 값(일봉 종가)은 `trade_date: "YYYY-MM-DD"`.
 * - 실패는 `ContractError`(경로·기대·실제)로 던진다. 호출자는 이를 "계약 불일치" 오류 상태로 그린다.
 */

export const SCHEMA = {
  health: 'ui.health.v1',
  safety: 'ui.safety.v1',
  indexStrip: 'ui.index_strip.v1',
  symbolSearch: 'ui.symbol_search.v1',
  symbolDictionary: 'ui.symbol_dictionary.v1',
} as const;

export type SchemaName = (typeof SCHEMA)[keyof typeof SCHEMA];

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

function fail(path: string, expected: string, value: unknown): never {
  throw new ContractError(path, expected, describe(value));
}

function obj(value: unknown, path: string): Record<string, unknown> {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) fail(path, '객체', value);
  return value as Record<string, unknown>;
}

function has(o: Record<string, unknown>, key: string, path: string): unknown {
  if (!Object.prototype.hasOwnProperty.call(o, key)) fail(`${path}.${key}`, '필드', undefined);
  return o[key];
}

function str(value: unknown, path: string): string {
  if (typeof value !== 'string') fail(path, '문자열', value);
  return value;
}

function strOrNull(value: unknown, path: string): string | null {
  if (value === null) return null;
  return str(value, path);
}

function num(value: unknown, path: string): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) fail(path, '유한 숫자', value);
  return value;
}

function numOrNull(value: unknown, path: string): number | null {
  if (value === null) return null;
  return num(value, path);
}

function boolOrNull(value: unknown, path: string): boolean | null {
  if (value === null) return null;
  if (typeof value !== 'boolean') fail(path, '불리언 또는 null', value);
  return value;
}

function arr(value: unknown, path: string): unknown[] {
  if (!Array.isArray(value)) fail(path, '배열', value);
  return value;
}

function oneOf<T extends string>(value: unknown, path: string, allowed: readonly T[]): T {
  if (typeof value !== 'string' || !(allowed as readonly string[]).includes(value)) {
    fail(path, allowed.join('|'), value);
  }
  return value as T;
}

function oneOfOrNull<T extends string>(value: unknown, path: string, allowed: readonly T[]): T | null {
  if (value === null) return null;
  return oneOf(value, path, allowed);
}

/** §14: 시각 필드는 전부 RFC3339 UTC(`Z` 또는 `±00:00`) 또는 null + 사유. */
const RFC3339_UTC = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]00:00)$/;
const DATE_ONLY = /^\d{4}-\d{2}-\d{2}$/;

function time(value: unknown, path: string): string {
  const s = str(value, path);
  if (!RFC3339_UTC.test(s) || Number.isNaN(Date.parse(s))) fail(path, 'RFC3339 UTC 시각', value);
  return s;
}

function timeOrNull(value: unknown, path: string): string | null {
  if (value === null) return null;
  return time(value, path);
}

/** 날짜만 있는 값(일봉 종가의 거래일) — 달력에 있는 "YYYY-MM-DD". */
function dateOrNull(value: unknown, path: string): string | null {
  if (value === null) return null;
  const s = str(value, path);
  const ms = Date.parse(`${s}T00:00:00Z`);
  if (!DATE_ONLY.test(s) || Number.isNaN(ms) || new Date(ms).toISOString().slice(0, 10) !== s) {
    fail(path, 'YYYY-MM-DD 날짜', value);
  }
  return s;
}

function intOrNull(value: unknown, path: string): number | null {
  if (value === null) return null;
  const n = num(value, path);
  if (!Number.isInteger(n) || n < 0) fail(path, '0 이상 정수 또는 null', value);
  return n;
}

/** 객체에 `blank_reason` 이 있으면 문자열|null 로 읽는다(§14 일반 규칙: 모르는 값의 사유는 같은 객체에). */
function blankReasonOptional(o: Record<string, unknown>, path: string): string | null {
  if (!Object.prototype.hasOwnProperty.call(o, 'blank_reason')) return null;
  return strOrNull(o.blank_reason, `${path}.blank_reason`);
}

/** §14 가 필드 목록에 `blank_reason` 을 적은 객체는 키가 반드시 있어야 한다. */
function blankReasonRequired(o: Record<string, unknown>, path: string): string | null {
  return strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`);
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
  /** 전환기 값은 `LEGACY_IMPORT`. 어휘가 §14 에 닫혀 있지 않아 원문으로만 표시한다. */
  kind: string;
  files: SourceFile[];
}

export interface Envelope<S extends SchemaName, D> {
  schema: S;
  snapshot_id: string;
  generated_at: string;
  source: Source;
  data: D;
}

const SNAPSHOT_ID = /^[0-9a-f]{16}$/;

function parseSource(value: unknown, path: string): Source {
  const o = obj(value, path);
  const files = arr(has(o, 'files', path), `${path}.files`).map((f, i) => {
    const p = `${path}.files[${i}]`;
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

function parseEnvelope<S extends SchemaName, D>(
  raw: unknown,
  schema: S,
  parseData: (data: unknown, path: string) => D,
): Envelope<S, D> {
  const o = obj(raw, '$');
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

// ─────────────────────────────── ui.health.v1 ───────────────────────────────

export interface ImporterState {
  /** 임포터 스레드 생존. false = 게시된 스냅샷이 동결된 채 남아 있을 수 있음(주의 띠 한 건). */
  alive: boolean | null;
  last_tick_at: string | null;
  blank_reason: string | null;
}

/**
 * §14 가 이름을 적은 필드만 읽는다. `build`·`assets`·`read_models`·`sources[]`·`ws` 는 하위 필드 이름이
 * 설명으로만 적혀 있어 키가 있는지만 확인하고 화면에 그리지 않는다.
 */
export interface HealthData {
  service: string | null;
  bind: string | null;
  pid: number | null;
  started_at: string | null;
  process_mode: string | null;
  source_kind: string | null;
  poll_interval_ms: number | null;
  importer: ImporterState | null;
  blank_reason: string | null;
}

export type HealthEnvelope = Envelope<typeof SCHEMA.health, HealthData>;

function parseHealthData(value: unknown, path: string): HealthData {
  const o = obj(value, path);
  for (const key of ['build', 'assets', 'read_models', 'ws']) has(o, key, path);
  arr(has(o, 'sources', path), `${path}.sources`);
  return {
    service: strOrNull(has(o, 'service', path), `${path}.service`),
    bind: strOrNull(has(o, 'bind', path), `${path}.bind`),
    pid: intOrNull(has(o, 'pid', path), `${path}.pid`),
    started_at: timeOrNull(has(o, 'started_at', path), `${path}.started_at`),
    process_mode: strOrNull(has(o, 'process_mode', path), `${path}.process_mode`),
    source_kind: strOrNull(has(o, 'source_kind', path), `${path}.source_kind`),
    poll_interval_ms: numOrNull(has(o, 'poll_interval_ms', path), `${path}.poll_interval_ms`),
    importer: nullableObj(has(o, 'importer', path), `${path}.importer`, (r, p) => ({
      alive: boolOrNull(has(r, 'alive', p), `${p}.alive`),
      last_tick_at: timeOrNull(has(r, 'last_tick_at', p), `${p}.last_tick_at`),
      blank_reason: blankReasonOptional(r, p),
    })),
    blank_reason: blankReasonOptional(o, path),
  };
}

export function parseHealth(raw: unknown): HealthEnvelope {
  return parseEnvelope(raw, SCHEMA.health, parseHealthData);
}

// ─────────────────────────────── ui.safety.v1 ───────────────────────────────

export interface RunnerState {
  alive: boolean | null;
  pid: number | null;
  /** 워치독 점검 시각. 점검 주기의 3배를 넘으면 백엔드가 verdict·heartbeat 를 null + "낡음" 사유로 보낸다. */
  last_check_at: string | null;
  /** `last_check_at` 시점의 heartbeat 나이. */
  heartbeat_age_sec: number | null;
  watchdog_verdict: string | null;
  blank_reason: string | null;
}

export interface EntryState {
  paused: boolean | null;
  reason: string | null;
  since: string | null;
  blank_reason: string | null;
}

export interface KillState {
  active: boolean | null;
  reason: string | null;
  blank_reason: string | null;
}

/** 조치 요청 한 건. 원장 행에 id·제목이 없으면 null — 사유는 `owner_requests.blank_reason` 에 온다(항목 단위 허용). */
export interface OwnerRequestItem {
  id: string | null;
  title: string | null;
  severity: string | null;
  since: string | null;
}

export interface OwnerRequests {
  open: number | null;
  attention: number | null;
  items: OwnerRequestItem[];
  blank_reason: string | null;
}

export interface SafetyAlert {
  code: string;
  severity: string | null;
  detail: string | null;
  /** 경보의 기준 시각(export 에서 온 경보는 export 시각). */
  as_of: string | null;
}

/**
 * §14 표면 스냅샷 신선도(생산자 값 그대로). 정상 = `LIVE` 하나, 나머지는 주의 한 건(사유 포함).
 * `OFFLINE` = export 전, `BROKEN` = 파일 손상. `source.files[].status`(OK·MISSING·UNREADABLE·STALE)와는 다른 어휘다.
 */
export const SURFACE_SNAPSHOT_STATUSES = ['LIVE', 'FALLBACK', 'DEGRADED', 'STALE', 'OFFLINE', 'BROKEN'] as const;
export type SurfaceSnapshotStatus = (typeof SURFACE_SNAPSHOT_STATUSES)[number];

export interface SurfaceSnapshot {
  as_of: string | null;
  age_sec: number | null;
  status: SurfaceSnapshotStatus | null;
  blank_reason: string | null;
}

/** 표면 스냅샷이 정상(`LIVE`)인지. */
export function snapshotLive(snap: SurfaceSnapshot | null): boolean {
  return snap !== null && snap.status === 'LIVE';
}

/**
 * T4 세션 칩의 원천 — 워커 `quote_poll.json` 의 `session`(백엔드 phase 원문).
 * 파일이 5분 넘게 갱신되지 않으면 phase = null · status = "STALE" + 사유. 화면은 시간표로 추정하지 않는다.
 */
export interface MarketSession {
  kr_phase: string | null;
  us_phase: string | null;
  as_of: string | null;
  /** 형식 미정: `STALE` 만 이름이 적혀 있다. 나머지는 원문 표시. */
  status: string | null;
  blank_reason: string | null;
}

export interface SafetyData {
  mode: string | null;
  env: string | null;
  order_capability: string | null;
  order_capability_reason: string | null;
  runner: RunnerState | null;
  entry: EntryState | null;
  kill: KillState | null;
  /** 형식 미정(수 또는 목록) — 건수로 정규화한다. */
  pending_control_requests: number | null;
  owner_requests: OwnerRequests | null;
  alerts: SafetyAlert[];
  surface_snapshot: SurfaceSnapshot | null;
  market_session: MarketSession | null;
  /** export 가 STALE 이거나 경로 불일치로 값을 null 로 낸 사유 등(최상위). */
  blank_reason: string | null;
}

export type SafetyEnvelope = Envelope<typeof SCHEMA.safety, SafetyData>;

function nullableObj<T>(value: unknown, path: string, parse: (o: Record<string, unknown>, path: string) => T): T | null {
  if (value === null) return null;
  return parse(obj(value, path), path);
}

function idString(value: unknown, path: string): string {
  if (typeof value === 'string') return value;
  if (typeof value === 'number' && Number.isFinite(value)) return String(value);
  fail(path, '문자열 또는 숫자 id', value);
}

function countOrNull(value: unknown, path: string): number | null {
  if (value === null) return null;
  if (Array.isArray(value)) return value.length;
  const n = num(value, path);
  if (!Number.isInteger(n) || n < 0) fail(path, '0 이상 정수 또는 목록', value);
  return n;
}

function parseSafetyData(value: unknown, path: string): SafetyData {
  const o = obj(value, path);
  return {
    mode: strOrNull(has(o, 'mode', path), `${path}.mode`),
    env: strOrNull(has(o, 'env', path), `${path}.env`),
    order_capability: strOrNull(has(o, 'order_capability', path), `${path}.order_capability`),
    order_capability_reason: strOrNull(has(o, 'order_capability_reason', path), `${path}.order_capability_reason`),
    runner: nullableObj(has(o, 'runner', path), `${path}.runner`, (r, p) => ({
      alive: boolOrNull(has(r, 'alive', p), `${p}.alive`),
      pid: intOrNull(has(r, 'pid', p), `${p}.pid`),
      last_check_at: timeOrNull(has(r, 'last_check_at', p), `${p}.last_check_at`),
      heartbeat_age_sec: numOrNull(has(r, 'heartbeat_age_sec', p), `${p}.heartbeat_age_sec`),
      watchdog_verdict: strOrNull(has(r, 'watchdog_verdict', p), `${p}.watchdog_verdict`),
      blank_reason: blankReasonRequired(r, p),
    })),
    entry: nullableObj(has(o, 'entry', path), `${path}.entry`, (e, p) => ({
      paused: boolOrNull(has(e, 'paused', p), `${p}.paused`),
      reason: strOrNull(has(e, 'reason', p), `${p}.reason`),
      since: timeOrNull(has(e, 'since', p), `${p}.since`),
      blank_reason: blankReasonOptional(e, p),
    })),
    kill: nullableObj(has(o, 'kill', path), `${path}.kill`, (k, p) => ({
      active: boolOrNull(has(k, 'active', p), `${p}.active`),
      reason: strOrNull(has(k, 'reason', p), `${p}.reason`),
      blank_reason: blankReasonOptional(k, p),
    })),
    pending_control_requests: countOrNull(
      has(o, 'pending_control_requests', path),
      `${path}.pending_control_requests`,
    ),
    owner_requests: nullableObj(has(o, 'owner_requests', path), `${path}.owner_requests`, (r, p) => ({
      open: countOrNull(has(r, 'open', p), `${p}.open`),
      attention: countOrNull(has(r, 'attention', p), `${p}.attention`),
      items: arr(has(r, 'items', p), `${p}.items`).map((it, i) => {
        const ip = `${p}.items[${i}]`;
        const io = obj(it, ip);
        const rawId = has(io, 'id', ip);
        return {
          id: rawId === null ? null : idString(rawId, `${ip}.id`),
          title: strOrNull(has(io, 'title', ip), `${ip}.title`),
          severity: strOrNull(has(io, 'severity', ip), `${ip}.severity`),
          since: timeOrNull(has(io, 'since', ip), `${ip}.since`),
        };
      }),
      blank_reason: blankReasonOptional(r, p),
    })),
    alerts: arr(has(o, 'alerts', path), `${path}.alerts`).map((a, i) => {
      const ap = `${path}.alerts[${i}]`;
      const ao = obj(a, ap);
      return {
        code: str(has(ao, 'code', ap), `${ap}.code`),
        severity: strOrNull(has(ao, 'severity', ap), `${ap}.severity`),
        detail: strOrNull(has(ao, 'detail', ap), `${ap}.detail`),
        as_of: timeOrNull(has(ao, 'as_of', ap), `${ap}.as_of`),
      };
    }),
    surface_snapshot: nullableObj(has(o, 'surface_snapshot', path), `${path}.surface_snapshot`, (s, p) => ({
      as_of: timeOrNull(has(s, 'as_of', p), `${p}.as_of`),
      age_sec: numOrNull(has(s, 'age_sec', p), `${p}.age_sec`),
      status: oneOfOrNull(has(s, 'status', p), `${p}.status`, SURFACE_SNAPSHOT_STATUSES),
      blank_reason: blankReasonOptional(s, p),
    })),
    market_session: nullableObj(has(o, 'market_session', path), `${path}.market_session`, (s, p) => ({
      kr_phase: strOrNull(has(s, 'kr_phase', p), `${p}.kr_phase`),
      us_phase: strOrNull(has(s, 'us_phase', p), `${p}.us_phase`),
      as_of: timeOrNull(has(s, 'as_of', p), `${p}.as_of`),
      status: strOrNull(has(s, 'status', p), `${p}.status`),
      blank_reason: blankReasonRequired(s, p),
    })),
    blank_reason: blankReasonRequired(o, path),
  };
}

export function parseSafety(raw: unknown): SafetyEnvelope {
  return parseEnvelope(raw, SCHEMA.safety, parseSafetyData);
}

// ─────────────────────────────── ui.index_strip.v1 ───────────────────────────────

export const INDEX_KINDS = ['INDEX', 'FUTURES', 'FX', 'VOLATILITY', 'SENTIMENT'] as const;
export type IndexKind = (typeof INDEX_KINDS)[number];
export const INDEX_STATUSES = ['LIVE', 'STALE', 'CLOSE', 'MISSING'] as const;
export type IndexStatus = (typeof INDEX_STATUSES)[number];

/** §14 항목 12 — 응답에 모두 있어야 한다(값을 모르면 MISSING + 사유). 보드 A·P-08 은 전부를 쓴다. */
export const INDEX_STRIP_KEYS = [
  'KOSPI',
  'KOSDAQ',
  'KR_NIGHT_FUTURES',
  'KR200_PERP',
  'USDKRW',
  'US_SPY',
  'US_QQQ',
  'US_DIA',
  'US_ES',
  'US_NQ',
  'VIX',
  'KR_FEAR_GREED',
] as const;

/** 상단 테이프(T3)가 싣는 7개 — 이 순서로. */
export const TAPE_KEYS = ['KOSPI', 'KOSDAQ', 'KR_NIGHT_FUTURES', 'USDKRW', 'US_ES', 'US_NQ', 'VIX'] as const;

/** 등락 기준(`change_basis`)이 있어야 등락을 싣는 항목 — 야간선물·perp(기준가가 특수하다). */
const CHANGE_BASIS_KEYS: readonly string[] = ['KR_NIGHT_FUTURES', 'KR200_PERP'];

export interface IndexItem {
  key: string;
  label: string;
  market: string | null;
  kind: IndexKind;
  value: number | null;
  change: number | null;
  /** 형식 미정: 백분율 단위(1.23 = 1.23%)로 읽는다. */
  change_pct: number | null;
  /** 등락 기준(생산자 문구 그대로). 야간선물·perp 는 이것이 없으면 등락을 싣지 않는다. */
  change_basis: string | null;
  as_of: string | null;
  /** 일봉 종가의 거래일 "YYYY-MM-DD" — 이때 `as_of` 는 null(시각 없음). */
  trade_date: string | null;
  session: string | null;
  status: IndexStatus;
  blank_reason: string | null;
  source: string | null;
}

/** 이 항목이 등락 기준을 요구하는지(야간선물·perp). */
export function needsChangeBasis(item: IndexItem): boolean {
  return CHANGE_BASIS_KEYS.includes(item.key);
}

/** 화면에 등락을 실어도 되는지 — 기준을 요구하는 항목은 `change_basis` 가 있을 때만(기준 없는 숫자는 싣지 않는다). */
export function changeShown(item: IndexItem): boolean {
  return !needsChangeBasis(item) || item.change_basis !== null;
}

export interface IndexStripData {
  items: IndexItem[];
  blank_reason: string | null;
}

export type IndexStripEnvelope = Envelope<typeof SCHEMA.indexStrip, IndexStripData>;

function parseIndexItem(value: unknown, path: string): IndexItem {
  const o = obj(value, path);
  return {
    key: str(has(o, 'key', path), `${path}.key`),
    label: str(has(o, 'label', path), `${path}.label`),
    market: strOrNull(has(o, 'market', path), `${path}.market`),
    kind: oneOf(has(o, 'kind', path), `${path}.kind`, INDEX_KINDS),
    value: numOrNull(has(o, 'value', path), `${path}.value`),
    change: numOrNull(has(o, 'change', path), `${path}.change`),
    change_pct: numOrNull(has(o, 'change_pct', path), `${path}.change_pct`),
    change_basis: strOrNull(has(o, 'change_basis', path), `${path}.change_basis`),
    as_of: timeOrNull(has(o, 'as_of', path), `${path}.as_of`),
    trade_date: dateOrNull(has(o, 'trade_date', path), `${path}.trade_date`),
    session: strOrNull(has(o, 'session', path), `${path}.session`),
    status: oneOf(has(o, 'status', path), `${path}.status`, INDEX_STATUSES),
    blank_reason: blankReasonRequired(o, path),
    source: strOrNull(has(o, 'source', path), `${path}.source`),
  };
}

export function parseIndexStrip(raw: unknown): IndexStripEnvelope {
  return parseEnvelope(raw, SCHEMA.indexStrip, (d, p) => {
    const o = obj(d, p);
    const keys = new Set<string>();
    const items = arr(has(o, 'items', p), `${p}.items`).map((it, i) => {
      const item = parseIndexItem(it, `${p}.items[${i}]`);
      if (keys.has(item.key)) fail(`${p}.items[${i}].key`, '고유한 key', item.key);
      keys.add(item.key);
      return item;
    });
    for (const key of INDEX_STRIP_KEYS) {
      if (!keys.has(key)) throw new ContractError(`${p}.items`, `항목 ${key}(§14 항목 12)`, '없음');
    }
    return { items, blank_reason: blankReasonOptional(o, p) };
  });
}

// ─────────────────────────────── ui.symbol_search.v1 ───────────────────────────────

export interface SymbolRef {
  code: string;
  name: string | null;
  market: string | null;
  /** 종목분석 주소의 시장. UI 는 시장을 추정하지 않으므로 null 이면 종목분석으로 이동하지 않는다. */
  analysis_market: string | null;
}

export interface SymbolSearchData {
  query: string;
  results: SymbolRef[];
  universe_count: number | null;
  blank_reason: string | null;
}

export type SymbolSearchEnvelope = Envelope<typeof SCHEMA.symbolSearch, SymbolSearchData>;

function parseSymbolRef(value: unknown, path: string): SymbolRef {
  const o = obj(value, path);
  return {
    code: str(has(o, 'code', path), `${path}.code`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    market: strOrNull(has(o, 'market', path), `${path}.market`),
    analysis_market: strOrNull(has(o, 'analysis_market', path), `${path}.analysis_market`),
  };
}

export function parseSymbolSearch(raw: unknown): SymbolSearchEnvelope {
  return parseEnvelope(raw, SCHEMA.symbolSearch, (d, p) => {
    const o = obj(d, p);
    return {
      query: str(has(o, 'query', p), `${p}.query`),
      results: arr(has(o, 'results', p), `${p}.results`).map((r, i) => parseSymbolRef(r, `${p}.results[${i}]`)),
      universe_count: countOrNull(has(o, 'universe_count', p), `${p}.universe_count`),
      blank_reason: blankReasonRequired(o, p),
    };
  });
}

// ─────────────────────────────── ui.symbol_dictionary.v1 ───────────────────────────────

/** §14 사전 열 — 이 이름들이 `columns` 에 모두 있어야 한다(열 순서는 응답의 `columns` 가 정한다). */
export const DICTIONARY_COLUMNS = ['code', 'name', 'name_en', 'market', 'analysis_market', 'name_ko'] as const;
type DictionaryColumn = (typeof DICTIONARY_COLUMNS)[number];

/** 사전 한 행 = 검색 결과 항목 + 영문명 · 한글명(`name_ko` 는 `name` 과 다를 때만 값, 같으면 null). */
export interface DictionaryEntry extends SymbolRef {
  name_en: string | null;
  name_ko: string | null;
}

/** 열 단위 응답(`columns` + `rows[[…]]`)을 행 객체로 읽은 것. 모르는 열은 버린다. */
export interface SymbolDictionaryData {
  rows: DictionaryEntry[];
  universe_count: number | null;
  blank_reason: string | null;
}

export type SymbolDictionaryEnvelope = Envelope<typeof SCHEMA.symbolDictionary, SymbolDictionaryData>;

export function parseSymbolDictionary(raw: unknown): SymbolDictionaryEnvelope {
  return parseEnvelope(raw, SCHEMA.symbolDictionary, (d, p) => {
    const o = obj(d, p);
    const columns = arr(has(o, 'columns', p), `${p}.columns`).map((c, i) => str(c, `${p}.columns[${i}]`));
    const at = {} as Record<DictionaryColumn, number>;
    for (const name of DICTIONARY_COLUMNS) {
      const i = columns.indexOf(name);
      if (i < 0) throw new ContractError(`${p}.columns`, `열 "${name}"`, '없음');
      at[name] = i;
    }
    const rows = arr(has(o, 'rows', p), `${p}.rows`).map((row, r) => {
      const rp = `${p}.rows[${r}]`;
      const cells = arr(row, rp);
      if (cells.length !== columns.length) throw new ContractError(rp, `${columns.length}칸 배열`, `${cells.length}칸`);
      const cell = (name: DictionaryColumn) => cells[at[name]];
      return {
        code: str(cell('code'), `${rp}.code`),
        name: strOrNull(cell('name'), `${rp}.name`),
        name_en: strOrNull(cell('name_en'), `${rp}.name_en`),
        market: strOrNull(cell('market'), `${rp}.market`),
        analysis_market: strOrNull(cell('analysis_market'), `${rp}.analysis_market`),
        name_ko: strOrNull(cell('name_ko'), `${rp}.name_ko`),
      };
    });
    return {
      rows,
      universe_count: countOrNull(has(o, 'universe_count', p), `${p}.universe_count`),
      blank_reason: blankReasonRequired(o, p),
    };
  });
}

// ─────────────────────────────── /ws/v1 변경 알림 ───────────────────────────────

/**
 * §14: `hello{seq}` · `invalidate{topic, snapshot_id, seq}`. 판별 필드 = `type`(생산자 hub.rs 와 같다).
 * `topic` = `safety` · `index_strip` · `symbols` — 주제 대응은 protocol.ts `topicForWs`. hello 의 `topics` 목록은 쓰지 않는다.
 */
export type WsMessage =
  | { type: 'hello'; seq: number }
  | { type: 'invalidate'; topic: string; snapshot_id: string; seq: number };

function seqValue(value: unknown, path: string): number {
  const n = num(value, path);
  if (!Number.isInteger(n) || n < 0) fail(path, '0 이상 정수', value);
  return n;
}

export function parseWsMessage(raw: unknown): WsMessage {
  const o = obj(raw, '$');
  const type = has(o, 'type', '$');
  if (type === 'hello') return { type, seq: seqValue(has(o, 'seq', '$'), '$.seq') };
  if (type === 'invalidate') {
    const snapshot = str(has(o, 'snapshot_id', '$'), '$.snapshot_id');
    if (!SNAPSHOT_ID.test(snapshot)) fail('$.snapshot_id', '16자리 소문자 hex', snapshot);
    return {
      type,
      topic: str(has(o, 'topic', '$'), '$.topic'),
      snapshot_id: snapshot,
      seq: seqValue(has(o, 'seq', '$'), '$.seq'),
    };
  }
  fail('$.type', '"hello"|"invalidate"', type);
}
