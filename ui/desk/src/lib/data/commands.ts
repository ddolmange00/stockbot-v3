/**
 * plan/UI.md §22 운영 명령 — `ui.human_command.v1`(무엇을 지금 보낼 수 있나) · `ui.human_command_receipt.v1`(보낸 명령이 지금
 * 어디에 있나) 타입·가드와 요청 함수.
 *
 * - 계좌 명령은 주문 계좌 줄(`order_accounts[].commands`)에만 온다 — 배포가 선언한 모의(KIS) · 실거래(토스) 계좌마다 자동매매 스위치
 *   (일시정지 · 재개 · 킬 해제 · 대사)와 주문 명령. Shadow 계좌는 없다(정민님 2026-10-21). `scopes` 는 플랫폼(종료 절차 · 정지) 하나.
 * - 데스크는 킬을 걸지 않는다 — 킬은 러너 자신과 `stockctl` 의 것. 스위치의 ON 이 킬 해제 → 재개를 보낸다.
 *
 * - 허용 여부·사유·revision·주의 문장은 전부 서버가 러너 자신의 상태로 정한다. 화면은 그대로 그린다(여기서 판정하지 않는다).
 * - 쓰기는 `POST /api/v1/commands` 하나. 같은 출처 페이지 + JSON + 서버가 GET 으로 준 토큰(`X-Desk-Token`)이 없으면 서버가 거절한다.
 * - 명령 id 는 화면이 만든다(`desk-…`): 같은 id 를 다시 보내면 서버가 첫 판정을 돌려준다(두 번 실행 없음).
 * - 이 모듈은 Worker 캐시를 거치지 않는다(쓰기와 그 영수증은 캐시 대상이 아니다).
 */
import {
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
  opt,
  parseEnvelope,
  str,
  strOrNull,
  timeOrNull,
  type Envelope,
} from './guard';
import { requestJson, type RequestError, type Result } from './http';

export const COMMAND_SCHEMA = { availability: 'ui.human_command.v1', receipt: 'ui.human_command_receipt.v1' } as const;

/** 데스크가 보낼 수 있는 계좌 · 플랫폼 명령(서버 `OFFERED`) — 위험 축소 넷(일시정지 · 대사 · 종료 절차 · 정지) + 수동 해제 둘(킬 해제 · 재개, 위험 증가 등급). */
export const COMMAND_KINDS = ['PAUSE_NEW_RISK', 'RESUME_NEW_RISK', 'KILL_RELEASE', 'REQUEST_RECONCILE', 'DRAIN', 'STOP'] as const;
export type CommandKind = (typeof COMMAND_KINDS)[number];
export const RISK_CLASSES = ['RISK_REDUCING', 'RISK_INCREASING', 'NEUTRAL'] as const;
export const BLOCKS = ['NOT_RUNNING', 'NOT_ALLOWED'] as const;
/** UNKNOWN = 원장에 행이 없고 이 표면이 전달 결과를 모름(표면 재기동 뒤 등) — 보내지 않았다는 뜻이 아니다. */
export const PHASES = ['SENDING', 'RECEIVED', 'DISPATCHED', 'APPLIED', 'REJECTED', 'FAILED', 'UNKNOWN'] as const;
/** 러너 자신의 제어 판독(`KillView`) — UNREADABLE 은 러너가 킬이 켜진 것으로 취급한다. */
export const CONTROL_STATES = ['ABSENT', 'CLEAR', 'ENGAGED', 'UNREADABLE'] as const;
export type ReceiptPhase = (typeof PHASES)[number];
export const INTAKES = ['ACCEPTED', 'ACCEPTED_STALE', 'REJECTED'] as const;
/** 계좌 명령은 주문 계좌 줄에 있다 — 범위 줄은 플랫폼 하나. */
export const SCOPES = ['PLATFORM'] as const;
/** §9-6 주문 계좌의 갈래 — KIS 모의 계좌 · 토스 실거래 계좌(켜기 전까지 꺼짐). */
export const LANES = ['PAPER', 'LIVE'] as const;
export type Lane = (typeof LANES)[number];
export const ORDER_VENUES = ['KIS_PAPER', 'TOSS'] as const;
/** 주문 계좌 줄의 자동매매 스위치 명령(서버 `ACCOUNT_SWITCH` · 실거래 켜기 · 끄기). */
export const SWITCH_KINDS = ['PAUSE_NEW_RISK', 'RESUME_NEW_RISK', 'KILL_RELEASE', 'LIVE_ENABLE', 'LIVE_DISABLE'] as const;
export type SwitchKind = (typeof SWITCH_KINDS)[number];
/**
 * §9-6 주문 명령(서버 `order_fields` 가 칸을 받는 종류와 켜기 · 끄기 · 취소). 실거래 켜기 · 끄기(`LIVE_ENABLE` · `LIVE_DISABLE`, §9-2)는
 * 서버 `OFFERED` 에 있어 실거래(LIVE) 계좌 줄의 `commands` 에 서버 판정과 함께 온다. 나머지는 `OFFERED` 에 들어가기 전까지 보낼 수 없다 —
 * 계좌 줄의 `commands` 에 없고 그 까닭이 `commands_blank_reason` 이다.
 */
export const ORDER_KINDS = ['NEW_ENTRY', 'ADD', 'REDUCE', 'EXIT', 'ORDER_MODIFY', 'ORDER_CANCEL', 'STOP_RAISE', 'TP_LINE', 'LOT_LINES', 'LIVE_ENABLE', 'LIVE_DISABLE'] as const;
export type OrderKind = (typeof ORDER_KINDS)[number];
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
  market: null;
  account_id: string | null;
  target: CommandTarget | null;
  revision: number | null;
  revision_blank_reason: string | null;
  /** 판독 불가(UNREADABLE)면 세 값이 null — "열림"으로 보이지 않는다. */
  control: CommandControl | null;
  commands: CommandRow[];
  gaps: { field: string; reason: string }[];
}

/** 계좌 제어 판독(킬 · 일시정지 · 대사 요청) — 판독 불가면 세 값이 null. */
export interface CommandControl {
  state: (typeof CONTROL_STATES)[number];
  kill_engaged: boolean | null;
  paused: boolean | null;
  reconcile_requested: boolean | null;
  blank_reason: string | null;
}

/** 주문 계좌 한 줄(서버 `order_accounts`) — 배포 설정이 모의 · 실거래로 선언하고 러너 명령 통로가 받는 계좌. */
export interface OrderAccount {
  lane: Lane;
  venue: (typeof ORDER_VENUES)[number];
  market: 'KR' | 'US';
  account_id: string;
  target: CommandTarget;
  /** 이 계좌 대상 명령이 비교받는 revision(러너 판독) — 없으면 그 사유. */
  revision: number | null;
  revision_blank_reason: string | null;
  control: CommandControl | null;
  control_blank_reason: string | null;
  /**
   * 지금 이 계좌로 보낼 수 있는 명령(서버 판정 그대로) — 자동매매 스위치(일시정지 · 재개 · 킬 해제 · 대사, 실거래면 켜기 · 끄기)와 주문 명령.
   * notice = 보낼 수 있는 브레이크에 붙는 러너 상태 주의(서버 문장). risk_class = 서버 등급(옛 서버는 null).
   */
  commands: AccountCommand[];
  commands_blank_reason: string | null;
}

export interface AccountCommand {
  kind: string;
  risk_class: (typeof RISK_CLASSES)[number] | null;
  allowed: boolean;
  block: string | null;
  blank_reason: string | null;
  notice: string | null;
}

export interface StaleObserved {
  stage: string;
  expected_revision: number;
  current_revision: number;
  at: string | null;
}

/** 서버가 정한 러너 처리 결과의 뜻(`command_handoff` reading) — 화면은 이 값을 문장으로 옮길 뿐이다. */
export const HANDOFF_READINGS = [
  'WORKING',
  'FILLED',
  'CANCELLED',
  'REJECTED',
  'CANCEL_SENT',
  'ORDER_GONE',
  'ORDER_STANDS',
  'FILLED_NO_REPLACE',
  'NOT_ISSUED',
  'ISSUED',
  'PROTECT_FILLED',
  'PROTECT_RECONCILED',
  'PROTECT_EXPIRED',
  'WAITING',
  'APPLIED',
  'ORDER_ENDED',
  'EXPIRED',
] as const;

/**
 * `ORDER_ENDED`(de 10-15 `HUMAN_ORDER_ENDED` — 취소 · 정정이 아무것도 하지 않음)의 원인 갈래. 원인 머리(`코드: …` 의 코드, 없으면
 * 원인 전체)로만 나눈다: 이미 끝난 상태 · 다른 명령이 이미 취소 · 정정 중 · 러너가 모르는 주문 · 시스템이 거두는 중(그 취소 사유 코드).
 */
export type OrderEnded =
  | { kind: 'STATE'; state: 'FILLED' | 'CANCELLED' | 'REJECTED' }
  | { kind: 'PENDING' }
  | { kind: 'UNKNOWN' }
  | { kind: 'WITHDRAWN'; reason: string };

export function orderEndedOf(cause: string): OrderEnded {
  const head = (cause.split(': ')[0] ?? '').trim();
  if (head === 'FILLED' || head === 'CANCELLED' || head === 'REJECTED') return { kind: 'STATE', state: head };
  // 다른 사람 명령의 취소가 진행 중(de 10-15: 러너는 CANCEL_PENDING 으로 답하지만, 취소 요청의 사유가 머리에 올 때도 같은 뜻).
  if (head === 'CANCEL_PENDING' || head === 'HUMAN_CANCEL' || head === 'HUMAN_MODIFY') return { kind: 'PENDING' };
  if (head === 'ORDER_UNKNOWN') return { kind: 'UNKNOWN' };
  return { kind: 'WITHDRAWN', reason: head };
}

/** 사람의 익절 주문인가(§9-3 U9, de `manage::is_take_profit_intent`): 주문 id `pm:<로트>:HUMAN_TP:<ns>`. */
export function isTakeProfitIntent(id: string): boolean {
  const parts = id.split(':');
  return id.startsWith('pm:') && parts.length >= 4 && parts[parts.length - 2] === 'HUMAN_TP' && /^\d+$/.test(parts[parts.length - 1] ?? '');
}

/** `코드: 원인` 의 원인(첫 `: ` 뒤) — 정정의 새 주문이 기다리는 브레이크처럼 겹친 원인의 안쪽. 없으면 null. */
export function innerCause(cause: string): string | null {
  const at = cause.indexOf(': ');
  return at < 0 ? null : cause.slice(at + 2).trim() || null;
}

/** 사람 주문 명령에 러너가 한 일(runtime gen 26 `human_handoff_resolutions`) — 원인이 주문이면 그 주문. */
export interface ReceiptHandoff {
  /** 해소 — 기다리는 중(`WAITING`)이면 null. */
  resolution: string | null;
  /** 등록 코드(나감 · 거부 · 정정의 경우) — 보호 위임의 해소는 null. */
  code: string | null;
  /** 주문 id · 거부 원인 코드 · 체결 id. */
  cause: string;
  resolved_at: string | null;
  reading: (typeof HANDOFF_READINGS)[number];
  /** 기다리는 중: 처음 기다린 시각 · 브레이크가 마지막으로 바뀐 시각(그 밖에는 null). */
  since: string | null;
  /** 주문 없이 로트에 적용(APPLIED — 손절 올림 · 익절선)의 전 · 후 가격(서버가 시장 자릿수로 바꾼 10진, 선이 없었거나 해제면 그쪽 null). */
  moved: { from: string | null; to: string | null } | null;
  /**
   * 사람의 추가 매수가 늘린 로트의 위험 예산(1R) 전 · 후(de f29b8c378 — 그 PM 링크의 기록). 산 만큼만 늘어(de 8d380f734) 주문이 덜 사고
   * 끝났으면 to = 정산된 값(settled), requested = 처음 요청한 값. 추가 매수가 아니거나 기록이 없으면 null.
   */
  risk_budget: { from: string; to: string; requested: string | null; settled: boolean } | null;
  updated_at: string | null;
  order: {
    intent_id: string;
    side: string;
    kind: string;
    limit_price: string | null;
    /** 시장가 매수의 최대 체결가(이 주문의 지정가). */
    ceiling: boolean;
    qty: string;
    filled: string;
    remaining: string;
    state: string;
    /** 사전 검사 거부 · 증권사 거부 코드. */
    refusal: string | null;
    /** 그 거부 분류 아래 거래처의 세부 코드(데스크가 말하는 것만 — 안전 감사 6차 OPPOSITE_BUY_KEPT). 옛 서버 · 없으면 null. */
    refusal_detail: string | null;
  } | null;
  /**
   * 사람의 매수를 지키느라 매도를 보내지 않았을 때(OPPOSITE_BUY_KEPT) 그 계좌 · 종목에 지금 걸린 매수(러너 기록) — 취소할 주문.
   * 그 거부가 아니면 null.
   */
  kept_buys: KeptBuy[] | null;
  kept_buys_blank_reason: string | null;
}

/** 매도를 막은 같은 종목의 매수 하나(러너 기록 — 취소 · 정정 명령이 판정하는 그대로). */
export interface KeptBuy {
  intent_id: string;
  /** 사람이 낸 주문(계획의 주체가 사람). 아니면 시스템 또는 출처를 적지 않은 주문. */
  human: boolean;
  limit_price: string | null;
  qty: string;
  filled: string;
  working: boolean;
  cancelling: boolean;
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
  /** 러너가 이 주문 명령에 한 일 — 주문 명령이 아니거나 아직이면 null(까닭은 handoff_blank_reason). 옛 서버면 칸 없음 = null. */
  handoff: ReceiptHandoff | null;
  handoff_blank_reason: string | null;
  /** 주문 문이 금액 · 비율로 정한 수량(T2.6) — 그런 주문의 영수증에만 있고, 다른 영수증 · 옛 서버는 null. */
  sized: ReceiptSized | null;
}

/** 주문 문이 받는 순간 정한 수량(서버 `SizedLine`) — 미리보기가 아니라 실제로 보낸 주 수. */
export interface ReceiptSized {
  qty: string;
  basis: 'AMOUNT' | 'CASH_PCT';
  pct_bp: number | null;
  amount: string | null;
  /** 그 수량을 정한 지정가. */
  price: string;
  capacity: { amount: string; unit: string; source: string; as_of: string | null };
  /** 매수: 금액 + 한 번 체결 수수료. 매도는 null. */
  cash_needed: string | null;
  sized_at: string;
}

export interface CommandsData {
  configured: boolean;
  blank_reason: string | null;
  csrf_token: string | null;
  /** 러너 human pipe 가 받는 계좌 전부. */
  pipe: { accounts: string[]; state_dir: string } | null;
  platform: {
    supervisor_live: boolean | null;
    supervisor_blank_reason: string | null;
    runtime_alive: boolean | null;
    lifecycle_state: string | null;
    runtime_blank_reason: string | null;
  } | null;
  scopes: CommandScope[];
  /** 주문 계좌(모의 · 실거래) — 자동매매 스위치와 §9-6 주문 창의 계좌 목록. */
  order_accounts: OrderAccount[];
  order_accounts_blank_reason: string | null;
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

function controlOf(value: unknown, path: string): CommandControl | null {
  if (value === null) return null;
  const c = obj(value, path);
  return {
    state: oneOf(has(c, 'state', path), `${path}.state`, CONTROL_STATES),
    kill_engaged: boolOrNull(has(c, 'kill_engaged', path), `${path}.kill_engaged`),
    paused: boolOrNull(has(c, 'paused', path), `${path}.paused`),
    reconcile_requested: boolOrNull(has(c, 'reconcile_requested', path), `${path}.reconcile_requested`),
    blank_reason: blankReasonRequired(c, path),
  };
}

function orderAccount(value: unknown, path: string): OrderAccount {
  const o = obj(value, path);
  const t = target(has(o, 'target', path), `${path}.target`);
  if (t === null) fail(`${path}.target`, '대상 객체', null);
  return {
    lane: oneOf(has(o, 'lane', path), `${path}.lane`, LANES),
    venue: oneOf(has(o, 'venue', path), `${path}.venue`, ORDER_VENUES),
    market: oneOf(has(o, 'market', path), `${path}.market`, ['KR', 'US'] as const),
    account_id: str(has(o, 'account_id', path), `${path}.account_id`),
    target: t,
    revision: numOrNull(has(o, 'revision', path), `${path}.revision`),
    revision_blank_reason: strOrNull(has(o, 'revision_blank_reason', path), `${path}.revision_blank_reason`),
    control: controlOf(has(o, 'control', path), `${path}.control`),
    control_blank_reason: strOrNull(opt(o, 'control_blank_reason'), `${path}.control_blank_reason`),
    commands: list(has(o, 'commands', path), `${path}.commands`, (c, p) => {
      const co = obj(c, p);
      return {
        kind: str(has(co, 'kind', p), `${p}.kind`),
        risk_class: oneOfOrNull(opt(co, 'risk_class') ?? null, `${p}.risk_class`, RISK_CLASSES),
        allowed: bool(has(co, 'allowed', p), `${p}.allowed`),
        block: strOrNull(has(co, 'block', p), `${p}.block`),
        blank_reason: strOrNull(has(co, 'blank_reason', p), `${p}.blank_reason`),
        notice: strOrNull(opt(co, 'notice') ?? null, `${p}.notice`),
      };
    }),
    commands_blank_reason: strOrNull(has(o, 'commands_blank_reason', path), `${path}.commands_blank_reason`),
  };
}

function scope(value: unknown, path: string): CommandScope {
  const o = obj(value, path);
  const control = has(o, 'control', path);
  return {
    scope: oneOf(has(o, 'scope', path), `${path}.scope`, SCOPES),
    market: has(o, 'market', path) === null ? null : fail(`${path}.market`, 'null(플랫폼 범위)', o.market),
    account_id: strOrNull(has(o, 'account_id', path), `${path}.account_id`),
    target: target(has(o, 'target', path), `${path}.target`),
    revision: numOrNull(has(o, 'revision', path), `${path}.revision`),
    revision_blank_reason: strOrNull(has(o, 'revision_blank_reason', path), `${path}.revision_blank_reason`),
    control: controlOf(control, `${path}.control`),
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
    handoff: parseHandoff(opt(o, 'handoff') ?? null, `${path}.handoff`),
    handoff_blank_reason: strOrNull(opt(o, 'handoff_blank_reason') ?? null, `${path}.handoff_blank_reason`),
    sized: parseSized(opt(o, 'sized'), `${path}.sized`),
  };
}

/** 영수증의 `sized`(T2.6) — 서버는 비면 칸을 빼고 보낸다(`skip_serializing_if`), 그래서 키마다 없음 = null. */
function parseSized(value: unknown, path: string): ReceiptSized | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const c = obj(has(o, 'capacity', path), `${path}.capacity`);
  const cp = `${path}.capacity`;
  return {
    qty: str(has(o, 'qty', path), `${path}.qty`),
    basis: oneOf(has(o, 'basis', path), `${path}.basis`, ['AMOUNT', 'CASH_PCT'] as const),
    pct_bp: numOrNull(opt(o, 'pct_bp'), `${path}.pct_bp`),
    amount: strOrNull(opt(o, 'amount'), `${path}.amount`),
    price: str(has(o, 'price', path), `${path}.price`),
    capacity: {
      amount: str(has(c, 'amount', cp), `${cp}.amount`),
      unit: str(has(c, 'unit', cp), `${cp}.unit`),
      source: str(has(c, 'source', cp), `${cp}.source`),
      as_of: strOrNull(opt(c, 'as_of'), `${cp}.as_of`),
    },
    cash_needed: strOrNull(opt(o, 'cash_needed'), `${path}.cash_needed`),
    sized_at: str(has(o, 'sized_at', path), `${path}.sized_at`),
  };
}

function parseHandoff(value: unknown, path: string): ReceiptHandoff | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const order = has(o, 'order', path);
  return {
    resolution: strOrNull(has(o, 'resolution', path), `${path}.resolution`),
    code: strOrNull(has(o, 'code', path), `${path}.code`),
    cause: str(has(o, 'cause', path), `${path}.cause`),
    resolved_at: timeOrNull(has(o, 'resolved_at', path), `${path}.resolved_at`),
    reading: oneOf(has(o, 'reading', path), `${path}.reading`, HANDOFF_READINGS),
    since: timeOrNull(opt(o, 'since') ?? null, `${path}.since`),
    updated_at: timeOrNull(opt(o, 'updated_at') ?? null, `${path}.updated_at`),
    moved: (() => {
      const m = opt(o, 'moved');
      if (m === null || m === undefined) return null;
      const mo = obj(m, `${path}.moved`);
      return { from: strOrNull(has(mo, 'from', `${path}.moved`), `${path}.moved.from`), to: strOrNull(has(mo, 'to', `${path}.moved`), `${path}.moved.to`) };
    })(),
    risk_budget: (() => {
      const r = opt(o, 'risk_budget');
      if (r === null || r === undefined) return null;
      const ro = obj(r, `${path}.risk_budget`);
      return {
        from: str(has(ro, 'from', `${path}.risk_budget`), `${path}.risk_budget.from`),
        to: str(has(ro, 'to', `${path}.risk_budget`), `${path}.risk_budget.to`),
        requested: strOrNull(opt(ro, 'requested') ?? null, `${path}.risk_budget.requested`),
        settled: opt(ro, 'settled') === true,
      };
    })(),
    order:
      order === null
        ? null
        : (() => {
            const p = `${path}.order`;
            const r = obj(order, p);
            return {
              intent_id: str(has(r, 'intent_id', p), `${p}.intent_id`),
              side: str(has(r, 'side', p), `${p}.side`),
              kind: str(has(r, 'kind', p), `${p}.kind`),
              limit_price: strOrNull(has(r, 'limit_price', p), `${p}.limit_price`),
              ceiling: bool(has(r, 'ceiling', p), `${p}.ceiling`),
              qty: str(has(r, 'qty', p), `${p}.qty`),
              filled: str(has(r, 'filled', p), `${p}.filled`),
              remaining: str(has(r, 'remaining', p), `${p}.remaining`),
              state: str(has(r, 'state', p), `${p}.state`),
              refusal: strOrNull(has(r, 'refusal', p), `${p}.refusal`),
              refusal_detail: strOrNull(opt(r, 'refusal_detail') ?? null, `${p}.refusal_detail`),
            };
          })(),
    kept_buys: (() => {
      const k = opt(o, 'kept_buys');
      if (k === null || k === undefined) return null;
      return list(k, `${path}.kept_buys`, (v, p) => {
        const b = obj(v, p);
        return {
          intent_id: str(has(b, 'intent_id', p), `${p}.intent_id`),
          human: bool(has(b, 'human', p), `${p}.human`),
          limit_price: strOrNull(has(b, 'limit_price', p), `${p}.limit_price`),
          qty: str(has(b, 'qty', p), `${p}.qty`),
          filled: str(has(b, 'filled', p), `${p}.filled`),
          working: bool(has(b, 'working', p), `${p}.working`),
          cancelling: bool(has(b, 'cancelling', p), `${p}.cancelling`),
        };
      });
    })(),
    kept_buys_blank_reason: strOrNull(opt(o, 'kept_buys_blank_reason') ?? null, `${path}.kept_buys_blank_reason`),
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
    order_accounts: list(has(o, 'order_accounts', path), `${path}.order_accounts`, orderAccount),
    order_accounts_blank_reason: strOrNull(has(o, 'order_accounts_blank_reason', path), `${path}.order_accounts_blank_reason`),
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

/** 범위 — 플랫폼(러너 스택 전체) 하나. 계좌 명령은 주문 계좌 줄에서(`orderAccountsOf`). */
export type ScopeKey = 'PLATFORM';

export function scopeOf(data: CommandsData, key: ScopeKey): CommandScope | null {
  return data.scopes.find((s) => s.scope === key) ?? null;
}

/** 시장 · 갈래로 거른 주문 계좌(서버 순서 — 모의 먼저, 그다음 실거래). */
export function orderAccountsOf(data: CommandsData, market: 'KR' | 'US' | null, lane: Lane | null = null): OrderAccount[] {
  return data.order_accounts.filter((o) => (market === null || o.market === market) && (lane === null || o.lane === lane));
}

/** 그 시장의 기본 주문 계좌 — 모의 계좌(정민님 2026-10-21), 없으면 첫 주문 계좌. */
export function defaultOrderAccount(accounts: readonly OrderAccount[], market: 'KR' | 'US'): OrderAccount | null {
  const mine = accounts.filter((o) => o.market === market);
  return mine.find((o) => o.lane === 'PAPER') ?? mine[0] ?? null;
}

/** 새 명령 id — `desk-` + 시각 + 난수(서버 규칙: 영숫자·-·_ 13–64자). */
export function newCommandId(prefix: string, nowMs: number, random: () => number): string {
  const rand = Array.from({ length: 12 }, () => Math.floor(random() * 36).toString(36)).join('');
  return `${prefix}${nowMs.toString(36)}-${rand}`;
}

// ─────────────────────────────── 요청 ───────────────────────────────

/** 서버의 JSON 오류(`error_code`·`error`) 또는 연결 실패(status 0) — 공통 계층(`http.ts`)의 모양. */
export type CommandError = RequestError;
export type { Result } from './http';

function request<T>(url: string, init: RequestInit, parse: (raw: unknown) => T): Promise<Result<T>> {
  // 쓰기(POST)는 공통 계층이 저절로 다시 보내지 않는다 — 명령이 두 번 가지 않는다.
  return requestJson(url, init, parse);
}

export function fetchCommands(): Promise<Result<CommandsEnvelope>> {
  return request('/api/v1/commands', { method: 'GET' }, parseCommands);
}

export function fetchReceipt(id: string): Promise<Result<ReceiptEnvelope>> {
  return request(`/api/v1/commands/receipt?id=${encodeURIComponent(id)}`, { method: 'GET' }, parseReceipt);
}

export interface CommandBody {
  command_id: string;
  kind: CommandKind | SwitchKind;
  target: CommandTarget;
  expected_revision: number;
  reason: string;
}

/**
 * 주문 명령의 칸(서버 `OrderAsk`) — 10진 문자열과 낱말만. 단위(scale)는 서버가 시장에 맞춰 정한다(화면은 고르지 않는다).
 * 칸 규칙(신규 진입의 손절선 필수 · 지정가에만 가격 · OPG 국장만 · CLS 미장 지정가만)은 서버 입구가 다시 거른다.
 */
export interface OrderFields {
  instrument_id?: string;
  side?: 'BUY';
  /** 사람 주문은 지정가만(T2.6, 정민님 2026-10-18 결정 8 — 시장가는 서버가 `DESK_ORDER_MARKET_REMOVED` 로 거부). */
  order_type?: 'LIMIT';
  qty?: string;
  limit_price?: string;
  tif?: 'DAY' | 'OPG' | 'CLS';
  stop_line?: string;
  tp_line?: string;
  /** 팝업의 두 번째 금액 확인에서만 true — 토스 거래처만 읽는다. */
  confirm_high_value?: true;
  /**
   * 지정가가 최우선 호가에서 서버 문턱 넘게 멀거나 거리를 잴 수 없을 때 사람이 확인했음 — 확인한 때만 true(리드 10-18). 서버 주문 문이
   * 없으면 `DESK_ORDER_CONFIRM_REQUIRED` 로 거부한다. 보낼지는 `orderTicket.ts` `SEND_CONFIRM_DEVIATION` 하나가 정한다.
   */
  confirm_deviation?: true;
  /** 신규 매수의 관리 플레이북(§9-3) — 없으면 칸 없음(존 기계 없는 관리). */
  playbook?: 'PB_PULL' | 'PB_BRK';
  /** STOP_RAISE: 보유 로트의 새 손절가(올리기만, §9-3 U8). */
  stop?: string;
  /** TP_LINE: 보유 로트의 새 익절선(de ad3a37ca5) — 싣지 않으면 익절선 해제. */
  tp?: string;
  /**
   * NEW_ENTRY · ADD · REDUCE: 수량 기준(T2.6, DESK-1018 §4.1 C1) — 없거나 SHARES 면 `qty`, AMOUNT 면 `amount`, CASH_PCT 면 `pct_bp`.
   * 금액 · 비율이면 `qty` 를 싣지 않는다 — 서버 주문 문이 받는 순간 계좌의 가용으로 정수 주를 정한다(영수증 `sized`).
   */
  qty_basis?: 'SHARES' | 'AMOUNT' | 'CASH_PCT';
  /** CASH_PCT: 가용의 몫, bp 1–10000(JSON 숫자). */
  pct_bp?: number;
  /** AMOUNT: 계좌 통화 금액, 10진 문자열(시장 가격 자릿수까지). */
  amount?: string;
  /**
   * 줄 기반 주문 창(T2 계약 10-19) — NEW_ENTRY · ADD: 매수 차수 1–5(엄격히 내려감, 1차는 바로, 2–5차는 그 가격 1 % 안에서 걸림 · 세션을
   * 넘겨 남음). `limit_price` + `qty` 와 섞지 않는다(그 둘 = 한 차수).
   */
  legs?: LinePrice[];
  /** NEW_ENTRY · LOT_LINES: 손절선 1–3(서로 다름, 수량 합 = 차수 합 · 로트 수량). LOT_LINES 는 바꿈(주당 올리기만). */
  stop_lines?: LinePrice[];
  /** NEW_ENTRY · LOT_LINES: 익절선 0–3(1차 위, 호가 단위, 수량 합 ≤ 합계). LOT_LINES 의 [] = 모두 지움. */
  tp_lines?: LinePrice[];
  /** NEW_ENTRY: 무효(종가) 가격(1차 아래 · 가장 낮은 손절 위), LOT_LINES: 가격 또는 `NONE`(지움). */
  invalidation_line?: string;
}

/** 줄 하나 — 가격(시장 자릿수 10진) · 수량(정수 주). */
export interface LinePrice {
  price: string;
  qty: string;
}

export interface OrderBody {
  command_id: string;
  kind: OrderKind;
  target: CommandTarget;
  expected_revision: number;
  reason: string;
  /** 보유 로트 · 주문 대상의 계좌(로트 · 주문 id 는 계좌를 담지 않는다) — 계좌 대상(SYSTEM)이면 싣지 않는다. */
  account?: string;
  payload?: OrderFields;
}

export function postCommand(token: string, body: CommandBody | OrderBody): Promise<Result<ReceiptEnvelope>> {
  return request(
    '/api/v1/commands',
    { method: 'POST', headers: { 'Content-Type': 'application/json', 'X-Desk-Token': token }, body: JSON.stringify(body) },
    parseReceipt,
  );
}
