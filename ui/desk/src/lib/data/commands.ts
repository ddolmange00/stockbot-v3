/**
 * plan/UI.md §22 운영 명령 — `ui.human_command.v1`(무엇을 지금 보낼 수 있나) · `ui.human_command_receipt.v1`(보낸 명령이 지금
 * 어디에 있나) 타입·가드와 요청 함수.
 *
 * - 허용 여부·사유·revision·주의 문장은 전부 서버가 러너 자신의 상태로 정한다. 화면은 그대로 그린다(여기서 판정하지 않는다).
 * - 쓰기는 `POST /api/v1/commands` 하나. 같은 출처 페이지 + JSON + 서버가 GET 으로 준 토큰(`X-Desk-Token`)이 없으면 서버가 거절한다.
 * - 명령 id 는 화면이 만든다(`desk-…`): 같은 id 를 다시 보내면 서버가 첫 판정을 돌려준다(두 번 실행 없음).
 * - 이 모듈은 Worker 캐시를 거치지 않는다(쓰기와 그 영수증은 캐시 대상이 아니다).
 */
import {
  ContractError,
  blankReasonRequired,
  boolOrNull,
  fail,
  has,
  list,
  num,
  numOrNull,
  obj,
  oneOf,
  oneOfOrNull,
  parseEnvelope,
  str,
  strOrNull,
  timeOrNull,
  type Envelope,
  type Obj,
} from './guard';

export const COMMAND_SCHEMA = { availability: 'ui.human_command.v1', receipt: 'ui.human_command_receipt.v1' } as const;

/** 데스크가 보낼 수 있는 명령(서버 `OFFERED`) — 위험 축소 다섯(브레이크·종료) + 수동 해제 둘(킬 해제 · 신규 진입 재개, 위험 증가 등급). */
export const COMMAND_KINDS = ['PAUSE_NEW_RISK', 'RESUME_NEW_RISK', 'KILL_ACTIVATE', 'KILL_RELEASE', 'REQUEST_RECONCILE', 'DRAIN', 'STOP'] as const;
export type CommandKind = (typeof COMMAND_KINDS)[number];
export const RISK_CLASSES = ['RISK_REDUCING', 'RISK_INCREASING', 'NEUTRAL'] as const;
export const BLOCKS = ['NOT_RUNNING', 'NOT_ALLOWED'] as const;
/** UNKNOWN = 원장에 행이 없고 이 표면이 전달 결과를 모름(표면 재기동 뒤 등) — 보내지 않았다는 뜻이 아니다. */
export const PHASES = ['SENDING', 'RECEIVED', 'DISPATCHED', 'APPLIED', 'REJECTED', 'FAILED', 'UNKNOWN'] as const;
/** 러너 자신의 제어 판독(`KillView`) — UNREADABLE 은 러너가 킬이 켜진 것으로 취급한다. */
export const CONTROL_STATES = ['ABSENT', 'CLEAR', 'ENGAGED', 'UNREADABLE'] as const;
export type ReceiptPhase = (typeof PHASES)[number];
export const INTAKES = ['ACCEPTED', 'ACCEPTED_STALE', 'REJECTED'] as const;
export const SCOPES = ['MARKET', 'PLATFORM'] as const;
export const REASON_LOG_STATUSES = ['OK', 'MISSING', 'DEFECTS', 'UNREADABLE'] as const;

export interface CommandRow {
  kind: CommandKind;
  risk_class: (typeof RISK_CLASSES)[number];
  allowed: boolean;
  block: (typeof BLOCKS)[number] | null;
  blank_reason: string | null;
  /** 서버가 붙인 주의 문장(예: 표면의 가동 판정 · 킬 해제 뒤에도 남는 일시정지). */
  notice: string | null;
}

export interface CommandTarget {
  kind: string;
  id: string;
}

export interface CommandScope {
  scope: (typeof SCOPES)[number];
  market: 'KR' | 'US' | null;
  account_id: string | null;
  target: CommandTarget | null;
  revision: number | null;
  revision_blank_reason: string | null;
  /** 판독 불가(UNREADABLE)면 세 값이 null — "열림"으로 보이지 않는다. */
  control: {
    state: (typeof CONTROL_STATES)[number];
    kill_engaged: boolean | null;
    paused: boolean | null;
    reconcile_requested: boolean | null;
    blank_reason: string | null;
  } | null;
  commands: CommandRow[];
  gaps: { field: string; reason: string }[];
}

export interface StaleObserved {
  stage: string;
  expected_revision: number;
  current_revision: number;
  at: string | null;
}

export interface Receipt {
  command_id: string;
  kind: string | null;
  target: CommandTarget | null;
  expected_revision: number | null;
  reason: string | null;
  reason_blank_reason: string | null;
  asked_at: string | null;
  phase: ReceiptPhase;
  in_flight: boolean;
  settled: boolean;
  ledger: {
    state: string;
    intake: (typeof INTAKES)[number];
    received_at: string | null;
    applied_at: string | null;
    expires_at: string | null;
    rejection: { reason: string; detail: string } | null;
    stale_observed: StaleObserved[];
  } | null;
  ledger_blank_reason: string | null;
  door_error: string | null;
}

export interface CommandsData {
  configured: boolean;
  blank_reason: string | null;
  csrf_token: string | null;
  /** 러너 human pipe 가 받는 계좌 전부(시장마다 하나). */
  pipe: { accounts: string[]; state_dir: string } | null;
  platform: {
    supervisor_live: boolean | null;
    supervisor_blank_reason: string | null;
    runtime_alive: boolean | null;
    lifecycle_state: string | null;
    runtime_blank_reason: string | null;
  } | null;
  scopes: CommandScope[];
  recent: Receipt[];
  recent_blank_reason: string | null;
  /** 사유 기록 파일(desk_command_reasons.jsonl) 상태 — 못 읽은 줄은 여기 보고된다. 통로 미설정이면 null. */
  reason_log: { status: (typeof REASON_LOG_STATUSES)[number]; blank_reason: string | null; defects: { line: number; reason: string }[] } | null;
  limits: { ttl_ms: number; rate_max: number; rate_window_ms: number; body_max_bytes: number; reason_max_chars: number; id_prefix: string };
}

export type CommandsEnvelope = Envelope<typeof COMMAND_SCHEMA.availability, CommandsData>;
export type ReceiptEnvelope = Envelope<typeof COMMAND_SCHEMA.receipt, Receipt>;

function bool(value: unknown, path: string): boolean {
  if (typeof value !== 'boolean') fail(path, '불리언', value);
  return value;
}

function target(value: unknown, path: string): CommandTarget | null {
  if (value === null) return null;
  const o = obj(value, path);
  return { kind: str(has(o, 'kind', path), `${path}.kind`), id: str(has(o, 'id', path), `${path}.id`) };
}

function commandRow(value: unknown, path: string): CommandRow {
  const o = obj(value, path);
  return {
    kind: oneOf(has(o, 'kind', path), `${path}.kind`, COMMAND_KINDS),
    risk_class: oneOf(has(o, 'risk_class', path), `${path}.risk_class`, RISK_CLASSES),
    allowed: bool(has(o, 'allowed', path), `${path}.allowed`),
    block: oneOfOrNull(has(o, 'block', path), `${path}.block`, BLOCKS),
    blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
    notice: strOrNull(has(o, 'notice', path), `${path}.notice`),
  };
}

function scope(value: unknown, path: string): CommandScope {
  const o = obj(value, path);
  const control = has(o, 'control', path);
  return {
    scope: oneOf(has(o, 'scope', path), `${path}.scope`, SCOPES),
    market: oneOfOrNull(has(o, 'market', path), `${path}.market`, ['KR', 'US'] as const),
    account_id: strOrNull(has(o, 'account_id', path), `${path}.account_id`),
    target: target(has(o, 'target', path), `${path}.target`),
    revision: numOrNull(has(o, 'revision', path), `${path}.revision`),
    revision_blank_reason: strOrNull(has(o, 'revision_blank_reason', path), `${path}.revision_blank_reason`),
    control:
      control === null
        ? null
        : (() => {
            const cp = `${path}.control`;
            const c = obj(control, cp);
            return {
              state: oneOf(has(c, 'state', cp), `${cp}.state`, CONTROL_STATES),
              kill_engaged: boolOrNull(has(c, 'kill_engaged', cp), `${cp}.kill_engaged`),
              paused: boolOrNull(has(c, 'paused', cp), `${cp}.paused`),
              reconcile_requested: boolOrNull(has(c, 'reconcile_requested', cp), `${cp}.reconcile_requested`),
              blank_reason: blankReasonRequired(c, cp),
            };
          })(),
    commands: list(has(o, 'commands', path), `${path}.commands`, commandRow),
    gaps: list(has(o, 'gaps', path), `${path}.gaps`, (g, p) => {
      const go = obj(g, p);
      return { field: str(has(go, 'field', p), `${p}.field`), reason: str(has(go, 'reason', p), `${p}.reason`) };
    }),
  };
}

export function parseReceiptData(value: unknown, path: string): Receipt {
  const o = obj(value, path);
  const ledger = has(o, 'ledger', path);
  const expected = has(o, 'expected_revision', path);
  return {
    command_id: str(has(o, 'command_id', path), `${path}.command_id`),
    kind: strOrNull(has(o, 'kind', path), `${path}.kind`),
    target: target(has(o, 'target', path), `${path}.target`),
    expected_revision: expected === null ? null : num(expected, `${path}.expected_revision`),
    reason: strOrNull(has(o, 'reason', path), `${path}.reason`),
    reason_blank_reason: strOrNull(has(o, 'reason_blank_reason', path), `${path}.reason_blank_reason`),
    asked_at: timeOrNull(has(o, 'asked_at', path), `${path}.asked_at`),
    phase: oneOf(has(o, 'phase', path), `${path}.phase`, PHASES),
    in_flight: bool(has(o, 'in_flight', path), `${path}.in_flight`),
    settled: bool(has(o, 'settled', path), `${path}.settled`),
    ledger:
      ledger === null
        ? null
        : (() => {
            const p = `${path}.ledger`;
            const l = obj(ledger, p);
            const rejection = has(l, 'rejection', p);
            return {
              state: str(has(l, 'state', p), `${p}.state`),
              intake: oneOf(has(l, 'intake', p), `${p}.intake`, INTAKES),
              received_at: timeOrNull(has(l, 'received_at', p), `${p}.received_at`),
              applied_at: timeOrNull(has(l, 'applied_at', p), `${p}.applied_at`),
              expires_at: timeOrNull(has(l, 'expires_at', p), `${p}.expires_at`),
              rejection:
                rejection === null
                  ? null
                  : (() => {
                      const r = obj(rejection, `${p}.rejection`);
                      return {
                        reason: str(has(r, 'reason', `${p}.rejection`), `${p}.rejection.reason`),
                        detail: str(has(r, 'detail', `${p}.rejection`), `${p}.rejection.detail`),
                      };
                    })(),
              stale_observed: list(has(l, 'stale_observed', p), `${p}.stale_observed`, (s, sp) => {
                const so = obj(s, sp);
                return {
                  stage: str(has(so, 'stage', sp), `${sp}.stage`),
                  expected_revision: num(has(so, 'expected_revision', sp), `${sp}.expected_revision`),
                  current_revision: num(has(so, 'current_revision', sp), `${sp}.current_revision`),
                  at: timeOrNull(has(so, 'at', sp), `${sp}.at`),
                };
              }),
            };
          })(),
    ledger_blank_reason: strOrNull(has(o, 'ledger_blank_reason', path), `${path}.ledger_blank_reason`),
    door_error: strOrNull(has(o, 'door_error', path), `${path}.door_error`),
  };
}

function limits(value: unknown, path: string): CommandsData['limits'] {
  const o = obj(value, path);
  const n = (k: string) => num(has(o, k, path), `${path}.${k}`);
  return {
    ttl_ms: n('ttl_ms'),
    rate_max: n('rate_max'),
    rate_window_ms: n('rate_window_ms'),
    body_max_bytes: n('body_max_bytes'),
    reason_max_chars: n('reason_max_chars'),
    id_prefix: str(has(o, 'id_prefix', path), `${path}.id_prefix`),
  };
}

export function parseCommandsData(value: unknown, path: string): CommandsData {
  const o = obj(value, path);
  const pipe = has(o, 'pipe', path);
  const platform = has(o, 'platform', path);
  return {
    configured: bool(has(o, 'configured', path), `${path}.configured`),
    blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
    csrf_token: strOrNull(has(o, 'csrf_token', path), `${path}.csrf_token`),
    pipe:
      pipe === null
        ? null
        : (() => {
            const p = obj(pipe, `${path}.pipe`);
            return {
              accounts: list(has(p, 'accounts', `${path}.pipe`), `${path}.pipe.accounts`, (a, ap) => str(a, ap)),
              state_dir: str(has(p, 'state_dir', `${path}.pipe`), `${path}.pipe.state_dir`),
            };
          })(),
    platform:
      platform === null
        ? null
        : (() => {
            const pp = `${path}.platform`;
            const p = obj(platform, pp);
            return {
              supervisor_live: boolOrNull(has(p, 'supervisor_live', pp), `${pp}.supervisor_live`),
              supervisor_blank_reason: strOrNull(has(p, 'supervisor_blank_reason', pp), `${pp}.supervisor_blank_reason`),
              runtime_alive: boolOrNull(has(p, 'runtime_alive', pp), `${pp}.runtime_alive`),
              lifecycle_state: strOrNull(has(p, 'lifecycle_state', pp), `${pp}.lifecycle_state`),
              runtime_blank_reason: strOrNull(has(p, 'runtime_blank_reason', pp), `${pp}.runtime_blank_reason`),
            };
          })(),
    scopes: list(has(o, 'scopes', path), `${path}.scopes`, scope),
    recent: list(has(o, 'recent', path), `${path}.recent`, parseReceiptData),
    recent_blank_reason: strOrNull(has(o, 'recent_blank_reason', path), `${path}.recent_blank_reason`),
    reason_log: (() => {
      const p = `${path}.reason_log`;
      const value = has(o, 'reason_log', path);
      if (value === null) return null;
      const l = obj(value, p);
      return {
        status: oneOf(has(l, 'status', p), `${p}.status`, REASON_LOG_STATUSES),
        blank_reason: strOrNull(has(l, 'blank_reason', p), `${p}.blank_reason`),
        defects: list(has(l, 'defects', p), `${p}.defects`, (d, dp) => {
          const dobj = obj(d, dp);
          return { line: num(has(dobj, 'line', dp), `${dp}.line`), reason: str(has(dobj, 'reason', dp), `${dp}.reason`) };
        }),
      };
    })(),
    limits: limits(has(o, 'limits', path), `${path}.limits`),
  };
}

export function parseCommands(raw: unknown): CommandsEnvelope {
  return parseEnvelope(raw, COMMAND_SCHEMA.availability, parseCommandsData);
}

export function parseReceipt(raw: unknown): ReceiptEnvelope {
  return parseEnvelope(raw, COMMAND_SCHEMA.receipt, parseReceiptData);
}

/** 범위 하나 — 시장(국장·미장) 또는 플랫폼. */
export type ScopeKey = 'KR' | 'US' | 'PLATFORM';

export function scopeOf(data: CommandsData, key: ScopeKey): CommandScope | null {
  return data.scopes.find((s) => (key === 'PLATFORM' ? s.scope === 'PLATFORM' : s.scope === 'MARKET' && s.market === key)) ?? null;
}

/** 새 명령 id — `desk-` + 시각 + 난수(서버 규칙: 영숫자·-·_ 13–64자). */
export function newCommandId(prefix: string, nowMs: number, random: () => number): string {
  const rand = Array.from({ length: 12 }, () => Math.floor(random() * 36).toString(36)).join('');
  return `${prefix}${nowMs.toString(36)}-${rand}`;
}

// ─────────────────────────────── 요청 ───────────────────────────────

/** 서버의 JSON 오류(`error_code`·`error`) 또는 연결 실패. */
export interface CommandError {
  status: number;
  code: string;
  message: string;
}

export type Result<T> = { ok: true; value: T; status: number } | { ok: false; error: CommandError };

async function readError(res: Response): Promise<CommandError> {
  try {
    const body = obj(await res.json(), '$') as Obj;
    return { status: res.status, code: String(body.error_code ?? res.status), message: String(body.error ?? res.statusText) };
  } catch {
    return { status: res.status, code: String(res.status), message: res.statusText || '응답 본문 없음' };
  }
}

async function request<T>(url: string, init: RequestInit, parse: (raw: unknown) => T): Promise<Result<T>> {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), 10_000);
  try {
    const res = await fetch(url, { ...init, signal: ctrl.signal, cache: 'no-store', credentials: 'same-origin' });
    if (!res.ok) return { ok: false, error: await readError(res) };
    return { ok: true, value: parse(await res.json()), status: res.status };
  } catch (e) {
    // 연결 끊김·시간 초과·응답이 계약과 다름 — 어느 것도 "서버가 거절했다"가 아니다(status 0).
    const message = e instanceof Error ? e.message : String(e);
    const code = ctrl.signal.aborted ? 'TIMEOUT' : e instanceof ContractError ? 'CONTRACT' : 'NETWORK';
    return { ok: false, error: { status: 0, code, message } };
  } finally {
    clearTimeout(timer);
  }
}

export function fetchCommands(): Promise<Result<CommandsEnvelope>> {
  return request('/api/v1/commands', { method: 'GET' }, parseCommands);
}

export function fetchReceipt(id: string): Promise<Result<ReceiptEnvelope>> {
  return request(`/api/v1/commands/receipt?id=${encodeURIComponent(id)}`, { method: 'GET' }, parseReceipt);
}

export interface CommandBody {
  command_id: string;
  kind: CommandKind;
  target: CommandTarget;
  expected_revision: number;
  reason: string;
}

export function postCommand(token: string, body: CommandBody): Promise<Result<ReceiptEnvelope>> {
  return request(
    '/api/v1/commands',
    { method: 'POST', headers: { 'Content-Type': 'application/json', 'X-Desk-Token': token }, body: JSON.stringify(body) },
    parseReceipt,
  );
}
