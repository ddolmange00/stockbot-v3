/**
 * plan/UI.md §14 조회 모델 v1(셸) — 타입과 런타임 가드. §15 브리핑 모델은 briefing.ts, 공통 부품은 guard.ts.
 *
 * 규칙
 * - 가드는 §14 에 적힌 필드만 통과시키고, 모르는 필드는 버린다(화면이 계약 밖 값을 그리지 않게).
 * - 값을 모르면 백엔드가 `null` + 같은 객체의 `blank_reason` 을 보낸다. 가드는 null 을 0·false·빈 문자열로 바꾸지 않는다.
 * - §14 가 형식을 정하지 않은 필드(아래 "형식 미정")는 문자열·숫자를 그대로 통과시키고 화면은 원문으로만 그린다.
 * - 시각은 전부 RFC3339 UTC(또는 null + 사유). 날짜만 있는 값(일봉 종가)은 `trade_date: "YYYY-MM-DD"`.
 * - 실패는 `ContractError`(경로·기대·실제)로 던진다. 호출자는 이를 "계약 불일치" 오류 상태로 그린다.
 */
import {
  ContractError,
  SNAPSHOT_ID,
  arr,
  blankReasonOptional,
  blankReasonRequired,
  boolOrNull,
  countOrNull,
  dateOrNull,
  fail,
  has,
  idString,
  intOrNull,
  list,
  nullableObj,
  num,
  numOrNull,
  obj,
  oneOf,
  oneOfOrNull,
  opt,
  parseEnvelope,
  str,
  strOrNull,
  timeOrNull,
  type Envelope,
  type Obj,
} from './guard';

export { ContractError, SOURCE_FILE_STATUSES, type Envelope, type Source, type SourceFile, type SourceFileStatus } from './guard';

export const SCHEMA = {
  health: 'ui.health.v1',
  safety: 'ui.safety.v1',
  indexStrip: 'ui.index_strip.v1',
  symbolSearch: 'ui.symbol_search.v1',
  symbolDictionary: 'ui.symbol_dictionary.v1',
  briefing: 'ui.briefing.v1',
  sectorFlow: 'ui.sector_flow.v1',
  calendar: 'ui.calendar.v1',
  eventRadar: 'ui.event_radar.v1',
  automation: 'ui.automation.v1',
  candidates: 'ui.candidate_row.v1',
  marketContext: 'ui.market_context.v1',
  /** T4 세션 칩 — 국장·미장 세션(러너 부팅 거래소 달력, 요청 때 계산 · 가드는 marketSession.ts). */
  marketSession: 'ui.market_session.v1',
  runtimeAuto: 'ui.runtime_auto.v1',
  runtimeAccount: 'ui.runtime_account.v1',
  runtimeHealth: 'ui.runtime_health.v1',
  discover: 'ui.discover.v1',
  screener: 'ui.screener.v1',
  account: 'ui.account.v1',
  dataHealth: 'ui.data_health.v1',
  logTail: 'ui.log_tail.v1',
  /** §21 지도·자료실(가드는 atlas.ts). */
  marketMap: 'ui.market_map.v1',
  knowledge: 'ui.knowledge.v1',
  reportLibrary: 'ui.report_library.v1',
  /** §21.1 관계망 섹터 계층(양 시장 한 문서). */
  sectorTree: 'ui.sector_tree.v1',
  /** §21.2 관계망 그래프(시장마다 한 문서). */
  sectorGraph: 'ui.sector_graph.v1',
  /** 시장 지도 장중 등락(시장마다 한 문서 — 2026-10-12, 가드는 atlasIntraday.ts). */
  atlasIntraday: 'ui.atlas_intraday.v1',
  /** DESK-1018 C4 알림 센터(시장마다 한 문서, 요청 때 계산 · 가드는 alertFeed.ts). */
  alertFeed: 'ui.alert_feed.v1',
  /** DESK-1018 C5 매크로 패널(물질화 모델 · WS 주제 `macro_panel`, 가드는 macroPanel.ts). */
  macroPanel: 'ui.macro_panel.v1',
  /** 브리핑 시장 방향(정민님 2026-10-27 — 판정 + 근거 + 옵션 한 줄, 물질화 모델 · WS 주제 `market_direction`, 가드는 marketDirection.ts). */
  marketDirection: 'ui.market_direction.v1',
} as const;

export type SchemaName = (typeof SCHEMA)[keyof typeof SCHEMA];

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
  /**
   * §16: 판정 원천 — `RUST_RUNTIME`(감독기 문서) · `LEGACY_PID`(legacy PID 파일). 이 키가 없는 생산자(단계 0 골든)는 legacy.
   * Rust 러너면 수명 상태·주문 능력(스냅샷 원문)·배포별 판정이 같이 온다.
   */
  source: string | null;
  lifecycle_state: string | null;
  broker_write_capable: boolean | null;
  /** 주문 권한 값이 없을 때 그 원인(서버 `broker_write_capable_blank_reason`, 11-02) — 이전 서버는 키 없음 = null. */
  broker_write_capable_blank_reason: string | null;
  /**
   * 감독기 단계(STARTING…STOPPING · STOPPED · FAILED)와 그 문서 시각·낡음(2026-10-11 af acd2be56) — 정지·실패 감독기는 마지막 문서가
   * 다음 기동 전까지 정본이라 `alive: false` 와 함께 온다. 낡음(`supervisor_stale`)은 살아 있어야 할 단계에서만 true. 이전 서버는 키 없음 = null.
   */
  supervisor_phase: string | null;
  supervisor_observed_at: string | null;
  supervisor_stale: boolean | null;
  deployments: { state_dir: string; alive: boolean | null; lifecycle_state: string | null; blank_reason: string | null }[];
  /** 배포별 러너 자체 `runtime_heartbeat`(1초마다 기록) — 감독기 판정과 나란히. 상태 = LIVE · STALE · MISSING · UNREADABLE(서버 값). */
  heartbeats: RunnerHeartbeat[];
}

export interface RunnerHeartbeat {
  state_dir: string;
  pid: number | null;
  /** heartbeat 의 실행 모드와 그 장소(KIS_PAPER · 실거래 · 옛 SHADOW 기동). */
  execution_mode: string | null;
  venue_kind: string | null;
  phase: string | null;
  sent_at: string | null;
  age_sec: number | null;
  status: string | null;
  blank_reason: string | null;
}

/** 계좌 하나의 러너 제어(runtime.sqlite kill_switch + human_account_control, 러너와 같은 판독기). state = ABSENT · CLEAR · ENGAGED · UNREADABLE. */
export interface ControlAccount {
  state_dir: string | null;
  account_id: string;
  market: string | null;
  state: string | null;
  blank_reason: string | null;
  /** 저장 사실이 말하는 실행 장소(KIS_PAPER · LIMITED_LIVE · 퇴역한 SHADOW · UNKNOWN) — 계좌 이름으로 추측하지 않는다(서버). */
  venue_kind: string | null;
  /** 이 계좌가 주문 계좌(배포가 선언한 모의 · 실거래 — 머리 값의 범위)인지. */
  order_account: boolean | null;
}

/** 주문 계좌가 아닌 계좌들(퇴역한 Shadow 장부 등)을 장소별로 — 머리 값에 합치지 않는다. */
export interface OtherVenue {
  venue_kind: string;
  on: boolean | null;
  account_ids: string[];
}

export interface KillAccount extends ControlAccount {
  engaged: boolean | null;
  /** 러너가 이 계좌의 신규 위험을 막는지(ENGAGED·UNREADABLE = true — 판독 불가는 킬로 취급). */
  blocks_new_risk: boolean | null;
  reason: string | null;
  actor: string | null;
  engaged_at: string | null;
}

export interface EntryAccount extends ControlAccount {
  paused: boolean | null;
  /** 제어 행 마지막 기록 시각(러너는 정지 시작 시각을 따로 저장하지 않는다). */
  updated_at: string | null;
}

export interface EntryState {
  paused: boolean | null;
  reason: string | null;
  since: string | null;
  blank_reason: string | null;
  /** `RUST_RUNTIME`(러너 runtime.sqlite) · `NOT_CONFIGURED`. 키가 없는 생산자(옛 골든)는 null. */
  source: string | null;
  /** 머리 값(paused)의 범위 — `ORDER_ACCOUNTS` = 배포가 선언한 주문 계좌(모의 · 실거래)만. */
  scope: string | null;
  accounts: EntryAccount[];
  other_venues: OtherVenue[];
}

export interface KillState {
  active: boolean | null;
  reason: string | null;
  blank_reason: string | null;
  source: string | null;
  /** 머리 값(active)의 범위 — `ORDER_ACCOUNTS` = 배포가 선언한 주문 계좌(모의 · 실거래)만. */
  scope: string | null;
  accounts: KillAccount[];
  other_venues: OtherVenue[];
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
  /**
   * 발생 id(§15 D12 = 코드와 발생 시점의 해시) — [확인] 기록의 키. 같은 경보가 export 마다 새 발생으로 다시 점멸하지 않게 한다.
   * id 를 싣지 않는 생산자(단계 0 골든)는 null — 그때 키는 code@as_of.
   */
  id: string | null;
  code: string;
  severity: string | null;
  detail: string | null;
  /** 발생 시각과 그 근거(`PRODUCER` = 생산자 사실 · `FIRST_SEEN` = 임포터가 처음 본 시각). */
  onset: string | null;
  onset_basis: string | null;
  /** 경보의 기준 시각(export 에서 온 경보는 export 시각). */
  as_of: string | null;
}

/**
 * §14 표면 스냅샷 신선도(생산자 값 그대로). 정상 = `LIVE` 하나, 나머지는 주의 한 건(사유 포함).
 * `OFFLINE` = export 전, `BROKEN` = 파일 손상. `source.files[].status`(OK·MISSING·UNREADABLE·STALE)와는 다른 어휘다.
 */
export const SURFACE_SNAPSHOT_STATUSES = ['LIVE', 'DEGRADED', 'STALE', 'OFFLINE', 'BROKEN'] as const;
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

export interface SafetyData {
  mode: string | null;
  /** 모드의 원천 — `RUST_RUNTIME`(러너 heartbeat, 세대 10)이면 legacy export 값이 아니다. 옛 모델은 null. */
  mode_source: string | null;
  mode_as_of: string | null;
  mode_blank_reason: string | null;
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
  /** export 가 STALE 이거나 경로 불일치로 값을 null 로 낸 사유 등(최상위). */
  blank_reason: string | null;
}

export type SafetyEnvelope = Envelope<typeof SCHEMA.safety, SafetyData>;

/** 계좌별 제어 행 목록(키가 없는 옛 생산자 = 빈 목록). */
function controlAccounts<T extends object>(
  value: unknown,
  path: string,
  extra: (o: Record<string, unknown>, p: string) => T,
): (ControlAccount & T)[] {
  if (value === null) return [];
  return arr(value, path).map((a, i) => {
    const ap = `${path}[${i}]`;
    const ao = obj(a, ap);
    return {
      state_dir: strOrNull(opt(ao, 'state_dir'), `${ap}.state_dir`),
      account_id: str(has(ao, 'account_id', ap), `${ap}.account_id`),
      market: strOrNull(opt(ao, 'market'), `${ap}.market`),
      state: strOrNull(opt(ao, 'state'), `${ap}.state`),
      blank_reason: blankReasonOptional(ao, ap),
      venue_kind: strOrNull(opt(ao, 'venue_kind'), `${ap}.venue_kind`),
      order_account: boolOrNull(opt(ao, 'order_account'), `${ap}.order_account`),
      ...extra(ao, ap),
    };
  });
}

/** 주문 계좌가 아닌 계좌의 장소별 묶음(키가 없는 옛 생산자 = 빈 목록). `flag` = 그 묶음의 값 키(active · paused). */
function otherVenues(value: unknown, path: string, flag: 'active' | 'paused'): OtherVenue[] {
  if (value === null) return [];
  return arr(value, path).map((v, i) => {
    const vp = `${path}[${i}]`;
    const vo = obj(v, vp);
    return {
      venue_kind: str(has(vo, 'venue_kind', vp), `${vp}.venue_kind`),
      on: boolOrNull(has(vo, flag, vp), `${vp}.${flag}`),
      account_ids: arr(has(vo, 'account_ids', vp), `${vp}.account_ids`).map((x, j) => str(x, `${vp}.account_ids[${j}]`)),
    };
  });
}

function parseSafetyData(value: unknown, path: string): SafetyData {
  const o = obj(value, path);
  return {
    mode: strOrNull(has(o, 'mode', path), `${path}.mode`),
    mode_source: strOrNull(opt(o, 'mode_source'), `${path}.mode_source`),
    mode_as_of: timeOrNull(opt(o, 'mode_as_of'), `${path}.mode_as_of`),
    mode_blank_reason: strOrNull(opt(o, 'mode_blank_reason'), `${path}.mode_blank_reason`),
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
      source: strOrNull(opt(r, 'source'), `${p}.source`),
      lifecycle_state: strOrNull(opt(r, 'lifecycle_state'), `${p}.lifecycle_state`),
      broker_write_capable: boolOrNull(opt(r, 'broker_write_capable'), `${p}.broker_write_capable`),
      broker_write_capable_blank_reason: strOrNull(opt(r, 'broker_write_capable_blank_reason'), `${p}.broker_write_capable_blank_reason`),
      supervisor_phase: strOrNull(opt(r, 'supervisor_phase'), `${p}.supervisor_phase`),
      supervisor_observed_at: timeOrNull(opt(r, 'supervisor_observed_at'), `${p}.supervisor_observed_at`),
      supervisor_stale: boolOrNull(opt(r, 'supervisor_stale'), `${p}.supervisor_stale`),
      deployments: opt(r, 'deployments') === null
        ? []
        : arr(opt(r, 'deployments'), `${p}.deployments`).map((d, i) => {
            const dp = `${p}.deployments[${i}]`;
            const dO = obj(d, dp);
            return {
              state_dir: str(has(dO, 'state_dir', dp), `${dp}.state_dir`),
              alive: boolOrNull(has(dO, 'alive', dp), `${dp}.alive`),
              lifecycle_state: strOrNull(has(dO, 'lifecycle_state', dp), `${dp}.lifecycle_state`),
              blank_reason: blankReasonRequired(dO, dp),
            };
          }),
      heartbeats: opt(r, 'heartbeats') === null
        ? []
        : arr(opt(r, 'heartbeats'), `${p}.heartbeats`).map((h, i) => {
            const hp = `${p}.heartbeats[${i}]`;
            const hO = obj(h, hp);
            return {
              state_dir: str(has(hO, 'state_dir', hp), `${hp}.state_dir`),
              pid: intOrNull(opt(hO, 'pid'), `${hp}.pid`),
              execution_mode: strOrNull(opt(hO, 'execution_mode'), `${hp}.execution_mode`),
              venue_kind: strOrNull(opt(hO, 'venue_kind'), `${hp}.venue_kind`),
              phase: strOrNull(opt(hO, 'phase'), `${hp}.phase`),
              sent_at: timeOrNull(opt(hO, 'sent_at'), `${hp}.sent_at`),
              age_sec: numOrNull(opt(hO, 'age_sec'), `${hp}.age_sec`),
              status: strOrNull(opt(hO, 'status'), `${hp}.status`),
              blank_reason: blankReasonOptional(hO, hp),
            };
          }),
    })),
    entry: nullableObj(has(o, 'entry', path), `${path}.entry`, (e, p) => ({
      paused: boolOrNull(has(e, 'paused', p), `${p}.paused`),
      reason: strOrNull(has(e, 'reason', p), `${p}.reason`),
      since: timeOrNull(has(e, 'since', p), `${p}.since`),
      blank_reason: blankReasonOptional(e, p),
      source: strOrNull(opt(e, 'source'), `${p}.source`),
      scope: strOrNull(opt(e, 'scope'), `${p}.scope`),
      other_venues: otherVenues(opt(e, 'other_venues'), `${p}.other_venues`, 'paused'),
      accounts: controlAccounts(opt(e, 'accounts'), `${p}.accounts`, (a, ap) => ({
        paused: boolOrNull(opt(a, 'paused'), `${ap}.paused`),
        updated_at: timeOrNull(opt(a, 'updated_at'), `${ap}.updated_at`),
      })),
    })),
    kill: nullableObj(has(o, 'kill', path), `${path}.kill`, (k, p) => ({
      active: boolOrNull(has(k, 'active', p), `${p}.active`),
      reason: strOrNull(has(k, 'reason', p), `${p}.reason`),
      blank_reason: blankReasonOptional(k, p),
      source: strOrNull(opt(k, 'source'), `${p}.source`),
      scope: strOrNull(opt(k, 'scope'), `${p}.scope`),
      other_venues: otherVenues(opt(k, 'other_venues'), `${p}.other_venues`, 'active'),
      accounts: controlAccounts(opt(k, 'accounts'), `${p}.accounts`, (a, ap) => ({
        engaged: boolOrNull(opt(a, 'engaged'), `${ap}.engaged`),
        blocks_new_risk: boolOrNull(opt(a, 'blocks_new_risk'), `${ap}.blocks_new_risk`),
        reason: strOrNull(opt(a, 'reason'), `${ap}.reason`),
        actor: strOrNull(opt(a, 'actor'), `${ap}.actor`),
        engaged_at: timeOrNull(opt(a, 'engaged_at'), `${ap}.engaged_at`),
      })),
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
        id: strOrNull(opt(ao, 'id'), `${ap}.id`),
        code: str(has(ao, 'code', ap), `${ap}.code`),
        severity: strOrNull(has(ao, 'severity', ap), `${ap}.severity`),
        detail: strOrNull(has(ao, 'detail', ap), `${ap}.detail`),
        onset: timeOrNull(opt(ao, 'onset'), `${ap}.onset`),
        onset_basis: strOrNull(opt(ao, 'onset_basis'), `${ap}.onset_basis`),
        as_of: timeOrNull(has(ao, 'as_of', ap), `${ap}.as_of`),
      };
    }),
    surface_snapshot: nullableObj(has(o, 'surface_snapshot', path), `${path}.surface_snapshot`, (s, p) => ({
      as_of: timeOrNull(has(s, 'as_of', p), `${p}.as_of`),
      age_sec: numOrNull(has(s, 'age_sec', p), `${p}.age_sec`),
      status: oneOfOrNull(has(s, 'status', p), `${p}.status`, SURFACE_SNAPSHOT_STATUSES),
      blank_reason: blankReasonOptional(s, p),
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

/**
 * §14 항목 10 — 응답에 모두 있어야 한다(값을 모르면 MISSING + 사유). 보드 A·P-08 은 전부를 쓴다.
 * 美 지수 선물(ES=F·NQ=F)은 2026-10-18 에 빠졌다 — 원천이 Yahoo 뿐이었고 약관이 자동 수집을 금지, 허용 무료 원천이 없다.
 */
export const INDEX_STRIP_KEYS = [
  'KOSPI',
  'KOSDAQ',
  'KR_NIGHT_FUTURES',
  'KR200_PERP',
  'USDKRW',
  'US_SPY',
  'US_QQQ',
  'US_DIA',
  'VIX',
  'KR_FEAR_GREED',
] as const;

/** 상단 테이프(T3)가 싣는 7개 — 이 순서로. 美 선물 두 칸 자리는 KIS 실시간 SPY·QQQ(2026-10-18). */
export const TAPE_KEYS = ['KOSPI', 'KOSDAQ', 'KR_NIGHT_FUTURES', 'USDKRW', 'US_SPY', 'US_QQQ', 'VIX'] as const;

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
  /** 값을 보류한 짧은 이유(백엔드 문구 — 예 "기준 다름 · 원값 −3.62%"). 없으면 화면은 "값 없음". */
  blank_label: string | null;
  source: string | null;
  /** 작은 차트(DESK-1101 §5-2) — 서버가 고른 최근 완료 세션 종가 + 늦으면 지금 값 한 점. 없으면 null + `spark_blank_reason`. */
  spark: IndexSpark | null;
  spark_blank_reason: string | null;
}

export const SPARK_KINDS = ['CLOSE', 'LIVE'] as const;
/** 점의 성격 — CLOSE = 끝난 세션의 종가, LIVE = 진행 중인 세션의 지금 값(종가가 아님). */
export type SparkKind = (typeof SPARK_KINDS)[number];

export interface IndexSparkPoint {
  /** 시장 현지 거래일 "YYYY-MM-DD". */
  date: string;
  value: number;
  kind: SparkKind;
}

export interface IndexSpark {
  /** 오래된 것부터. LIVE 점은 있으면 맨 끝 하나뿐(서버 규칙). */
  points: IndexSparkPoint[];
  /** 이력 원천(툴팁용). */
  source: string;
}

function parseSpark(o: Obj, path: string): IndexSpark {
  const points = list(has(o, 'points', path), `${path}.points`, (p, q) => {
    const po = obj(p, q);
    const d = dateOrNull(has(po, 'date', q), `${q}.date`);
    if (d === null) fail(`${q}.date`, '거래일', null);
    return { date: d, value: num(has(po, 'value', q), `${q}.value`), kind: oneOf(has(po, 'kind', q), `${q}.kind`, SPARK_KINDS) };
  });
  // LIVE 점은 끝에만 — 지금 값이 종가 사이에 끼어 종가처럼 읽히지 않게.
  points.forEach((p, i) => {
    if (p.kind === 'LIVE' && i !== points.length - 1) fail(`${path}.points[${i}].kind`, 'LIVE 는 마지막 점만', p.kind);
  });
  return { points, source: str(has(o, 'source', path), `${path}.source`) };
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
    blank_label: strOrNull(opt(o, 'blank_label') ?? null, `${path}.blank_label`),
    source: strOrNull(has(o, 'source', path), `${path}.source`),
    spark: nullableObj(opt(o, 'spark'), `${path}.spark`, parseSpark),
    spark_blank_reason: strOrNull(opt(o, 'spark_blank_reason'), `${path}.spark_blank_reason`),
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
      if (!keys.has(key)) throw new ContractError(`${p}.items`, `항목 ${key}(§14 항목 10)`, '없음');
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
