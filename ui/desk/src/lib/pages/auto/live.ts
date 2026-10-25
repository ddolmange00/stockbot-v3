/**
 * 실거래 계좌(STAGE-BOUNDARIES §9-6 ③) — `ui.runtime_live_accounts.v1`(`/api/v1/runtime/live-accounts`).
 *
 * 배포가 선언한 실거래(토스) 계좌마다 실거래 집행이 상태 파일에 적은 것: 거래처 상태, 켜기(ON) 판독과 그 명령 · 시각, 켜기 전제
 * 조건(거래처를 여는 열 단계 — 집행이 여는 순서 그대로 — 다음 집행이 적은 켜기 차단 여섯: 러너가 실거래 켜기를 거부하는 목록과 같다),
 * 신규 위험 가능, 증권사 현금 · 응답, 예비 손절과 그 최근 결과, 운영자에게 넘긴 주문, 운영자 알림, 증권사에 남은 매수, 강제 정지 기록.
 * 화면은 판정하지 않는다: 전제 조건의 충족 여부도, 켜짐 · 꺼짐도 서버가 집행 파일에서 옮긴 값이다.
 */
import { boolOrNull, fail, has, list, obj, oneOf, oneOfOrNull, parseEnvelope, str, strOrNull, timeOrNull, type Envelope, type Obj } from '../../data/guard';
import { decimalOrNull } from '../../data/runtime';
import { parseBrokerCash, type BrokerCash } from './paper';
import { moneyText } from './view';
import { kstStamp } from '../../format';

export const LIVE_ACCOUNTS_SCHEMA = 'ui.runtime_live_accounts.v1';
/** 모델 전체의 선언 상태. */
export const LIVE_STATUSES = ['DECLARED', 'NOT_DECLARED', 'NOT_CONFIGURED', 'UNREADABLE'] as const;
/** 전제 조건 한 줄 — 집행이 차단으로 적음 · 적지 않음 · 판정 못 함(거래처가 열리지 않음 · 파일 없음). */
export const PREREQUISITE_STATES = ['MET', 'BLOCKED', 'NOT_JUDGED'] as const;
/** 집행이 읽은 계좌의 켜기(사람 명령 원장의 실거래 승인). */
export const APPROVALS = ['ON', 'OFF', 'UNREADABLE'] as const;
export const LIVE_FRESHNESS = ['FRESH', 'STALE', 'NOT_JUDGED'] as const;
/** 계좌 설정의 상한 형태 — 금액(AMOUNT), 또는 증권사 평가금액(현금 + 보유 평가)의 비율(SHARE). */
export const CAP_FORMS = ['AMOUNT', 'SHARE'] as const;

/** 계좌 설정의 상한(서버 `cap_rule`) — 금액이면 두 금액, 비율이면 두 비율(퍼센트 글자, 서버가 만든 그대로). */
export interface CapRule {
  form: (typeof CAP_FORMS)[number];
  /** 금액 형태의 1회 · 하루 상한(10진 문자열) — 비율이면 null. */
  per_order: string | null;
  daily: string | null;
  /** 비율 형태의 1회 · 하루 상한(퍼센트, `30` · `100`) — 금액이면 null. */
  per_order_pct: string | null;
  daily_pct: string | null;
}

/**
 * 실거래 집행이 지금 신규 매수를 잡는 상한(서버 `caps_now`, 집행 상태 파일의 `caps` — 집행 쪽 `live_caps::cap_raw` 그대로).
 * 금액은 모두 10진 문자열. 상한을 셀 수 없으면 금액은 null 이고 그 코드가 refused_code(사유 사전).
 */
export interface CapsNow {
  /** 상한의 바탕 — 토스 평가금액(매수 가능 금액 + 보유 평가). */
  basis: string | null;
  basis_at: string | null;
  per_order: string | null;
  daily: string | null;
  /** 오늘(한국 날짜) 이미 보낸 신규 매수. */
  daily_sent: string | null;
  daily_left: string | null;
  /** 상한이 0(입금 전): 신규 매수는 모두 상한을 넘는다 — 오류가 아니다. */
  zero: boolean;
  refused_code: string | null;
  refused_detail: string | null;
}

export interface Prerequisite {
  /** 레지스트리 코드(LIVE_VENUE_UNDECLARED …) — 화면 말은 사유 사전. */
  code: string;
  state: (typeof PREREQUISITE_STATES)[number];
  blank_reason: string | null;
}

/** 증권사에 남았을 수 있는 이 계좌의 매수 하나(집행 장부) — 정지가 이 취소를 기다린다. */
export interface WorkingBuy {
  intent_id: string;
  /** 증권사 주문 id(`toss:<orderId>`) — 이름이 정해지기 전에는 null. */
  order_id: string | null;
  /** 집행 장부 상태(SUBMITTED · ACK · PARTIAL · PENDING_CANCEL · UNKNOWN_RECOVERY). */
  state: string;
  /** 취소가 나가 있음(집행 · 이 거래처의 종료 절차 · 끄기 · 같은 종목 매도). */
  cancel_sent: boolean;
}

/** 예비 손절 쓰기 하나의 결과(집행 `BackupOutcome`, `outcome` 표지) — 가격은 서버가 10진 문자열로 옮긴다. */
export interface BackupOutcome {
  outcome: string;
  symbol: string | null;
  /** 결과마다 다른 칸(trigger · from · to · expire_date · conditional_id · order_id · reason) — 글자 그대로. */
  detail: Readonly<Record<string, string>>;
}

/**
 * 익절 주문이 끝난 뒤 예비 손절을 아직 다시 걸지 못한 종목 하나(집행 `BackupRestoreWait` — 종료 절차의 남김 기록과 같은 모양,
 * 안전 감사 7차 후속 3): 그 종목의 로트와 증권사에 걸린 예비 손절 원문.
 */
export interface BackupRestore {
  symbol: string;
  account_id: string | null;
  /** 그 종목의 로트(로트 키 · 수량 · 손절가, 10진 문자열) — 종목만 적던 옛 집행의 것이면 null. */
  lots: { lot_key: string; qty: string; stop: string }[] | null;
  /** 증권사에 걸려 있는 예비 손절 한 줄(집행 원문 — 상태 · 수량 · 발동가) — 걸린 것이 없으면 null. */
  backup: string | null;
}

/** 실거래 집행이 주문을 남긴 채 강제로 멈춘 기록 — 다음 기동이 한 번 알리고 치울 때까지. */
export interface ForcedStop {
  forced_by: string | null;
  forced_at: string | null;
  /** 남았을 수 있는 매수(계좌 id 포함) — 읽지 못했으면 null 이고 그 까닭이 unknown_reason. */
  working_buys: { intent_id: string; account_id: string | null; order_id: string | null }[] | null;
  unknown_reason: string | null;
  /** 남았을 수 있는 익절 주문(안전 감사 6차) — 읽지 못했거나 옛 집행의 기록이면 null, 까닭은 touch_unknown_reason. */
  working_touch_orders: { intent_id: string; account_id: string | null; order_id: string | null }[] | null;
  /** 익절 주문이 끝난 뒤 예비 손절을 다시 걸지 못한 종목 — 그 로트와 예비 손절 원문까지. */
  backup_restore_pending: BackupRestore[] | null;
  touch_unknown_reason: string | null;
}

export interface LiveAccount {
  account_id: string;
  market: 'KR' | 'US';
  currency: string;
  venue: string;
  fee_schedule: string;
  declared_by: string;
  /** 계좌 설정의 1회 신규 위험 상한(금액, 10진 문자열) — 상한이 평가금액 비율이면 null(지금 금액은 caps_now). */
  order_notional_cap: string | null;
  /** 계좌 설정의 하루 신규 위험 상한(한국 날짜 기준) — 비율이면 null. */
  daily_new_risk_cap: string | null;
  /** 계좌 설정의 상한 형태 — 옛 서버의 응답이면 null. */
  cap_rule: CapRule | null;
  /** 집행이 지금 잡는 상한 — 거래처가 열리지 않았거나 옛 집행이면 null + 빈 사유(`reasons.caps_now`). */
  caps_now: CapsNow | null;
  /** 집행 상태 파일이 이 계좌를 적었나. */
  reported: boolean;
  venue_state: string | null;
  reason_code: string | null;
  approval: (typeof APPROVALS)[number] | null;
  approval_command_id: string | null;
  approval_since: string | null;
  /** ON 이 꺼진 것으로 읽히는 까닭(사유 레지스트리 exec — 선언이 바뀜). 집행 상태 파일에 그 칸이 생기기 전에는 null + 빈 사유. */
  approval_reason_code: string | null;
  prerequisites: Prerequisite[];
  new_risk_ready: boolean | null;
  order_capability: boolean | null;
  channel_connected: boolean | null;
  account_truth: string | null;
  token_rejected_at: string | null;
  account_answered_at: string | null;
  orders_listed_at: string | null;
  degraded: string[] | null;
  manual_intervention: string[] | null;
  /** 아무것도 막지 않는 운영자 알림(`코드: 설명` 한 줄씩, 오래된 것부터). */
  operator_notices: string[] | null;
  working_buys: WorkingBuy[] | null;
  /** 증권사에 남았을 수 있는 익절 주문(안전 감사 6차 — 매수와 같은 모양). 옛 집행의 파일이면 null + 빈 사유. */
  working_touch_orders: WorkingBuy[] | null;
  /** 우리 취소로 익절 주문이 끝난 뒤 예비 손절을 아직 다시 걸지 못한 종목(로트 · 예비 손절 원문까지) — 정지가 이것도 기다린다. */
  backup_restore_pending: BackupRestore[] | null;
  backup_stops: number | null;
  /** 예비 손절의 최근 결과(오래된 것부터). */
  backup_outcomes: BackupOutcome[] | null;
  broker_cash: BrokerCash | null;
  broker_cash_blank_reason: string | null;
  freshness: (typeof LIVE_FRESHNESS)[number];
  freshness_reason: string | null;
  blank_reason: string | null;
  /** 칸마다 서버가 붙인 빈 사유(`<칸>_blank_reason`, 문장). */
  reasons: Readonly<Record<string, string>>;
}

export interface LiveAccountsData {
  status: (typeof LIVE_STATUSES)[number];
  blank_reason: string | null;
  /** 켜기 전제 조건 코드 — 거래처를 여는 열 단계(집행이 여는 순서) 다음 집행의 켜기 차단 여섯, 그 순서. */
  prerequisites: string[];
  /** 강제 정지 기록 — 없으면 null 과 그 까닭(`reasons.forced_stop`). */
  forced_stop: ForcedStop | null;
  reasons: Readonly<Record<string, string>>;
  accounts: LiveAccount[];
  declaration_defects: string[];
  produced_at: string | null;
  gaps: { field: string; reason: string }[];
}

const CELL = '_blank_reason';

function strList(value: unknown, path: string): string[] | null {
  return value === null ? null : list(value, path, (v, p) => str(v, p));
}

function reasonsOf(o: Obj): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [key, value] of Object.entries(o)) {
    if (key.endsWith(CELL) && typeof value === 'string' && value !== '') out[key.slice(0, -CELL.length)] = value;
  }
  return out;
}

function bool(value: unknown, path: string): boolean {
  const b = boolOrNull(value, path);
  if (b === null) fail(path, '불리언', value);
  return b;
}

function parseWorkingBuy(value: unknown, path: string): WorkingBuy {
  const o = obj(value, path);
  return {
    intent_id: str(has(o, 'intent_id', path), `${path}.intent_id`),
    order_id: strOrNull(has(o, 'order_id', path), `${path}.order_id`),
    state: str(has(o, 'state', path), `${path}.state`),
    cancel_sent: bool(has(o, 'cancel_sent', path), `${path}.cancel_sent`),
  };
}

export function parseBackupOutcome(value: unknown, path: string): BackupOutcome {
  const o = obj(value, path);
  const detail: Record<string, string> = {};
  for (const [key, v] of Object.entries(o)) {
    if (key !== 'outcome' && key !== 'symbol' && typeof v === 'string') detail[key] = v;
  }
  return {
    outcome: str(has(o, 'outcome', path), `${path}.outcome`),
    symbol: Object.hasOwn(o, 'symbol') ? strOrNull(o.symbol, `${path}.symbol`) : null,
    detail,
  };
}

/** 예비 손절 복원 대기 한 종목 — 집행이 적은 모양(로트 · 예비 손절 원문까지), 종목만 적던 옛 집행의 것은 로트 null. */
export function parseBackupRestore(value: unknown, path: string): BackupRestore {
  if (typeof value === 'string') return { symbol: value, account_id: null, lots: null, backup: null };
  const o = obj(value, path);
  const lots = Object.hasOwn(o, 'lots') ? o.lots : null;
  return {
    symbol: str(has(o, 'symbol', path), `${path}.symbol`),
    account_id: Object.hasOwn(o, 'account_id') ? strOrNull(o.account_id, `${path}.account_id`) : null,
    lots:
      lots === null
        ? null
        : list(lots, `${path}.lots`, (l, p) => {
            const lo = obj(l, p);
            return {
              lot_key: str(has(lo, 'lot_key', p), `${p}.lot_key`),
              qty: str(has(lo, 'qty', p), `${p}.qty`),
              stop: str(has(lo, 'stop', p), `${p}.stop`),
            };
          }),
    backup: Object.hasOwn(o, 'backup') ? strOrNull(o.backup, `${path}.backup`) : null,
  };
}

/**
 * 예비 손절 복원 대기 한 종목의 말 — 종목, 그 로트(로트 · 수량 · 손절가), 증권사에 예비 손절이 걸려 있는지. 걸린 것의 원문(상태 ·
 * 수량 · 발동가)은 툴팁 몫(`backup`). 로트를 적지 않은 옛 집행의 기록이면 그렇다고 말한다.
 */
export function backupRestoreText(r: BackupRestore): string {
  const lots =
    r.lots === null
      ? '로트를 적지 않은 옛 집행의 기록'
      : r.lots.length === 0
        ? '남은 로트 없음'
        : r.lots.map((l) => `${l.lot_key} ${l.qty}주 · 손절 ${l.stop}`).join(' / ');
  const backup = r.backup === null ? '증권사 예비 손절 없음' : '증권사 예비 손절이 로트만큼 서지 않음';
  return `${r.symbol}(${lots} — ${backup})`;
}

/** 예비 손절 복원 대기 종목들의 툴팁 — 종목마다 증권사에 걸린 예비 손절의 집행 원문, 없으면 그렇다고. */
export function backupRestoreTip(rs: readonly BackupRestore[]): string {
  return rs.map((r) => `${r.symbol}: ${r.backup ?? '증권사 예비 손절 없음'}`).join(' · ');
}

function parseForcedStop(value: unknown, path: string): ForcedStop | null {
  if (value === null) return null;
  const o = obj(value, path);
  const buys = has(o, 'working_buys', path);
  const field = (k: string): unknown => (Object.hasOwn(o, k) ? o[k] : null);
  const touch = field('working_touch_orders');
  const restore = field('backup_restore_pending');
  return {
    forced_by: strOrNull(has(o, 'forced_by', path), `${path}.forced_by`),
    forced_at: timeOrNull(has(o, 'forced_at', path), `${path}.forced_at`),
    working_buys:
      buys === null
        ? null
        : list(buys, `${path}.working_buys`, (b, p) => {
            const bo = obj(b, p);
            const opt = (k: string) => (Object.hasOwn(bo, k) ? strOrNull(bo[k], `${p}.${k}`) : null);
            return { intent_id: str(has(bo, 'intent_id', p), `${p}.intent_id`), account_id: opt('account_id'), order_id: opt('order_id') };
          }),
    unknown_reason: strOrNull(has(o, 'unknown_reason', path), `${path}.unknown_reason`),
    working_touch_orders:
      touch === null
        ? null
        : list(touch, `${path}.working_touch_orders`, (t, p) => {
            const to = obj(t, p);
            const opt = (k: string) => (Object.hasOwn(to, k) ? strOrNull(to[k], `${p}.${k}`) : null);
            return { intent_id: str(has(to, 'intent_id', p), `${p}.intent_id`), account_id: opt('account_id'), order_id: opt('order_id') };
          }),
    backup_restore_pending: restore === null ? null : list(restore, `${path}.backup_restore_pending`, parseBackupRestore),
    touch_unknown_reason: strOrNull(field('touch_unknown_reason'), `${path}.touch_unknown_reason`),
  };
}

function parsePrerequisite(value: unknown, path: string): Prerequisite {
  const o = obj(value, path);
  return {
    code: str(has(o, 'code', path), `${path}.code`),
    state: oneOf(has(o, 'state', path), `${path}.state`, PREREQUISITE_STATES),
    blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
  };
}

function parseCapRule(value: unknown, path: string): CapRule | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const opt = (k: string) => (Object.hasOwn(o, k) ? strOrNull(o[k], `${path}.${k}`) : null);
  const form = oneOf(has(o, 'form', path), `${path}.form`, CAP_FORMS);
  return {
    form,
    per_order: Object.hasOwn(o, 'per_order') ? decimalOrNull(o.per_order, `${path}.per_order`) : null,
    daily: Object.hasOwn(o, 'daily') ? decimalOrNull(o.daily, `${path}.daily`) : null,
    per_order_pct: opt('per_order_pct'),
    daily_pct: opt('daily_pct'),
  };
}

function parseCapsNow(value: unknown, path: string): CapsNow | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const d = (k: string) => decimalOrNull(has(o, k, path), `${path}.${k}`);
  return {
    basis: d('basis'),
    basis_at: timeOrNull(has(o, 'basis_at', path), `${path}.basis_at`),
    per_order: d('per_order'),
    daily: d('daily'),
    daily_sent: d('daily_sent'),
    daily_left: d('daily_left'),
    zero: boolOrNull(has(o, 'zero', path), `${path}.zero`) === true,
    refused_code: strOrNull(has(o, 'refused_code', path), `${path}.refused_code`),
    refused_detail: strOrNull(has(o, 'refused_detail', path), `${path}.refused_detail`),
  };
}

function parseLiveAccount(value: unknown, path: string): LiveAccount {
  const o = obj(value, path);
  const s = (k: string) => strOrNull(has(o, k, path), `${path}.${k}`);
  const b = (k: string) => boolOrNull(has(o, k, path), `${path}.${k}`);
  const t = (k: string) => timeOrNull(has(o, k, path), `${path}.${k}`);
  const stops = has(o, 'backup_stops', path);
  const buys = has(o, 'working_buys', path);
  const touch = Object.hasOwn(o, 'working_touch_orders') ? o.working_touch_orders : null;
  const restore = Object.hasOwn(o, 'backup_restore_pending') ? o.backup_restore_pending : null;
  const outcomes = has(o, 'backup_outcomes', path);
  return {
    account_id: str(has(o, 'account_id', path), `${path}.account_id`),
    market: oneOf(has(o, 'market', path), `${path}.market`, ['KR', 'US'] as const),
    currency: str(has(o, 'currency', path), `${path}.currency`),
    venue: str(has(o, 'venue', path), `${path}.venue`),
    fee_schedule: str(has(o, 'fee_schedule', path), `${path}.fee_schedule`),
    declared_by: str(has(o, 'declared_by', path), `${path}.declared_by`),
    order_notional_cap: decimalOrNull(has(o, 'order_notional_cap', path), `${path}.order_notional_cap`),
    daily_new_risk_cap: decimalOrNull(has(o, 'daily_new_risk_cap', path), `${path}.daily_new_risk_cap`),
    cap_rule: parseCapRule(Object.hasOwn(o, 'cap_rule') ? o.cap_rule : null, `${path}.cap_rule`),
    caps_now: parseCapsNow(Object.hasOwn(o, 'caps_now') ? o.caps_now : null, `${path}.caps_now`),
    reported: bool(has(o, 'reported', path), `${path}.reported`),
    venue_state: s('venue_state'),
    reason_code: s('reason_code'),
    approval: oneOfOrNull(has(o, 'approval', path), `${path}.approval`, APPROVALS),
    approval_command_id: s('approval_command_id'),
    approval_since: t('approval_since'),
    approval_reason_code: Object.hasOwn(o, 'approval_reason_code') ? s('approval_reason_code') : null,
    prerequisites: list(has(o, 'prerequisites', path), `${path}.prerequisites`, parsePrerequisite),
    new_risk_ready: b('new_risk_ready'),
    order_capability: b('order_capability'),
    channel_connected: b('channel_connected'),
    account_truth: s('account_truth'),
    token_rejected_at: t('token_rejected_at'),
    account_answered_at: t('account_answered_at'),
    orders_listed_at: t('orders_listed_at'),
    degraded: strList(has(o, 'degraded', path), `${path}.degraded`),
    manual_intervention: strList(has(o, 'manual_intervention', path), `${path}.manual_intervention`),
    operator_notices: strList(has(o, 'operator_notices', path), `${path}.operator_notices`),
    working_buys: buys === null ? null : list(buys, `${path}.working_buys`, parseWorkingBuy),
    working_touch_orders: touch === null ? null : list(touch, `${path}.working_touch_orders`, parseWorkingBuy),
    backup_restore_pending: restore === null ? null : list(restore, `${path}.backup_restore_pending`, parseBackupRestore),
    backup_outcomes: outcomes === null ? null : list(outcomes, `${path}.backup_outcomes`, parseBackupOutcome),
    // 예비 손절은 개수만 화면에 — 항목의 모양은 집행 쪽 것(lot 키 · 가격)이라 여기서 다시 읽지 않는다.
    backup_stops: Array.isArray(stops) ? stops.length : null,
    broker_cash: parseBrokerCash(has(o, 'broker_cash', path), `${path}.broker_cash`),
    broker_cash_blank_reason: s('broker_cash_blank_reason'),
    freshness: oneOf(has(o, 'freshness', path), `${path}.freshness`, LIVE_FRESHNESS),
    freshness_reason: s('freshness_reason'),
    blank_reason: s('blank_reason'),
    reasons: reasonsOf(o),
  };
}

function parseLiveAccountsData(value: unknown, path: string): LiveAccountsData {
  const o = obj(value, path);
  return {
    status: oneOf(has(o, 'status', path), `${path}.status`, LIVE_STATUSES),
    blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
    prerequisites: list(has(o, 'prerequisites', path), `${path}.prerequisites`, (v, p) => str(v, p)),
    forced_stop: parseForcedStop(has(o, 'forced_stop', path), `${path}.forced_stop`),
    reasons: reasonsOf(o),
    accounts: list(has(o, 'accounts', path), `${path}.accounts`, parseLiveAccount),
    declaration_defects: list(has(o, 'declaration_defects', path), `${path}.declaration_defects`, (v, p) => str(v, p)),
    produced_at: timeOrNull(has(o, 'produced_at', path), `${path}.produced_at`),
    gaps: list(has(o, 'gaps', path), `${path}.gaps`, (g, p) => {
      const go = obj(g, p);
      return { field: str(has(go, 'field', p), `${p}.field`), reason: str(has(go, 'reason', p), `${p}.reason`) };
    }),
  };
}

export type LiveAccountsEnvelope = Envelope<typeof LIVE_ACCOUNTS_SCHEMA, LiveAccountsData>;

export function parseLiveAccountsModel(raw: unknown): LiveAccountsEnvelope {
  return parseEnvelope(raw, LIVE_ACCOUNTS_SCHEMA, parseLiveAccountsData);
}

/** `ui.runtime_live_accounts.v1` 주소(인자 없음 — 선언된 실거래 계좌 전부). */
export function liveAccountsPath(): string {
  return '/api/v1/runtime/live-accounts';
}

const nonZero = (value: string) => /[1-9]/.test(value);

/**
 * 계좌의 신규 매수 상한 두 줄 — 설정(금액, 또는 토스 평가금액의 비율)과 집행이 지금 잡는 금액. 서버 값만 옮긴다:
 * 상한을 셀 수 없으면 그 코드의 말(`codeWord` — 사유 사전), 평가금액 0 이면 입금 전이라 신규 매수가 없다는 사실(오류 아님).
 */
export function capsLines(a: LiveAccount, codeWord: (code: string) => string): { rule: string; now: string | null } {
  const money = (value: string) => moneyText(value, a.currency);
  const amounts = (perOrder: string | null, daily: string | null) =>
    perOrder !== null && daily !== null ? `1회 상한 ${money(perOrder)} · 하루 상한 ${money(daily)}` : null;
  const rule = a.cap_rule;
  if (rule === null) {
    return { rule: amounts(a.order_notional_cap, a.daily_new_risk_cap) ?? '상한 — 서버가 상한 형태를 알리지 않음(옛 서버)', now: null };
  }
  if (rule.form === 'AMOUNT') {
    return { rule: amounts(rule.per_order, rule.daily) ?? '상한 금액 — 서버 값 없음', now: null };
  }
  const ruleText = `상한 — 토스 계좌 전체 평가금액(국장 · 미장 함께, 현금 + 보유 평가)의 1회 ${rule.per_order_pct ?? '?'}% · 하루 ${rule.daily_pct ?? '?'}%(하루 상한은 두 시장이 나눠 씀)`;
  const c = a.caps_now;
  if (c === null) return { rule: ruleText, now: `지금 금액 — ${a.reasons.caps_now ?? '집행이 아직 적지 않음'}` };
  if (c.refused_code !== null) return { rule: ruleText, now: `지금 신규 매수 막힘 — ${codeWord(c.refused_code)}` };
  const at = c.basis_at ? ` (${kstStamp(c.basis_at)} 기준)` : '';
  if (c.basis !== null && !nonZero(c.basis)) {
    return { rule: ruleText, now: `토스 계좌 전체 평가금액 ${money(c.basis)}${at} — 입금 전이라 상한 0, 신규 매수 없음(오류 아님)` };
  }
  if (c.per_order === null || c.daily_left === null) return { rule: ruleText, now: '지금 금액 — 집행이 상한 금액을 적지 않음' };
  const basis = c.basis !== null ? `토스 계좌 전체 평가금액 ${money(c.basis)}${at} → ` : '';
  const left = nonZero(c.daily_left) ? `오늘 남은 ${money(c.daily_left)}` : '오늘 하루 상한을 다 씀 — 오늘 신규 매수 없음';
  return { rule: ruleText, now: `${basis}1회 ${money(c.per_order)} · ${left}` };
}

/**
 * 토스 계좌 전체 평가금액 한 줄(F25 M3 — KR-LIVE-1 · US-LIVE-1 은 토스 계좌 하나): 집행이 상한을 잡을 때 쓴 계좌 전체 평가
 * (`caps_now.basis`, 국장 계좌면 원, 미장 계좌면 같은 계좌를 달러로) 중 국장 계좌 것을 고르고, 없으면 미장 계좌 것. 두 계좌 값을 더하지
 * 않는다 — 같은 계좌를 두 통화로 적은 값이라 더하면 두 배. 비율 상한 계좌가 없거나 값이 없으면 null.
 */
export function tossAccountTotal(accounts: readonly LiveAccount[]): { account: LiveAccount; basis: string; at: string | null } | null {
  const stated = accounts.filter((a) => a.cap_rule?.form === 'SHARE' && a.caps_now?.basis != null);
  const pick = stated.find((a) => a.market === 'KR') ?? stated[0];
  if (!pick || !pick.caps_now || pick.caps_now.basis === null) return null;
  return { account: pick, basis: pick.caps_now.basis, at: pick.caps_now.basis_at };
}

/** 계좌 하나의 켜기 판정 요약 — 서버 값 그대로 고른다(새 판정을 만들지 않는다): 켜짐 · 꺼짐 · 읽지 못함 · 집행 미보고. */
export function approvalOf(a: LiveAccount): 'ON' | 'OFF' | 'UNREADABLE' | 'NOT_REPORTED' {
  return a.approval ?? 'NOT_REPORTED';
}

/** 집행 장부의 매수 상태 말(`WorkingBuy.state`). */
export const WORKING_BUY_WORD: Readonly<Record<string, string>> = {
  SUBMITTED: '보냄',
  ACK: '증권사 접수',
  PARTIAL: '일부 체결',
  PENDING_CANCEL: '취소 요청 중',
  UNKNOWN_RECOVERY: '결과 확인 중',
};

/** 예비 손절 결과 표지의 말(`BackupOutcome.outcome`) — 집행 코드의 뜻 그대로. */
export const BACKUP_OUTCOME_WORD: Readonly<Record<string, string>> = {
  PLACED: '걸음',
  MOVED: '발동가 올림',
  CANCELLED: '로트가 없어 취소',
  ADOPTED: '응답을 잃은 주문을 목록에서 우리 것으로 확인',
  CLEARED: '응답을 잃은 주문이 목록에 없어 기록 정리',
  RENEWED: '만기가 가까워 갱신',
  VANISHED: '증권사 목록에서 사라짐 — 운영자 확인',
  FOREIGN: '이 거래처가 자기 것으로 증명하지 못한 조건 주문(토스 앱에서 직접 건 손절 포함) — 손대지 않음, 한 번만 알림',
  DUPLICATE_CANCELLED: '대체한 우리 손절이 다시 서 있어 취소함',
  FIRED_AFTER_SALE_REFUSED: '우리 매도 뒤 발동해 거부됨(예상된 중복)',
  SOLD_OUTSIDE_BOOK: '장부 밖에서 팔림 — 운영자 판단',
  FAILED: '쓰기 실패',
};

/** 예비 손절 결과 한 줄 — 표지 말과 결과마다의 칸(가격 · 만기 · 실패 까닭). 모르는 표지는 그렇다고 말하고 원문은 툴팁. */
export function backupOutcomeLine(o: BackupOutcome): { text: string; known: boolean } {
  const word = BACKUP_OUTCOME_WORD[o.outcome];
  const d = o.detail;
  const extra =
    o.outcome === 'PLACED' && d.trigger
      ? ` · 발동가 ${d.trigger}`
      : o.outcome === 'MOVED' && d.from && d.to
        ? ` · ${d.from} → ${d.to}`
        : o.outcome === 'RENEWED' && d.expire_date
          ? ` · ${d.expire_date}까지`
          : '';
  const head = o.symbol ? `${o.symbol} ` : '';
  return word ? { text: `${head}${word}${extra}`, known: true } : { text: `${head}집행이 새로 적은 결과 종류`, known: false };
}

/** `계좌 의도: 코드: 설명` 한 줄(운영자에게 넘김)을 의도와 나머지로. */
export function escalationParts(line: string): { intent: string; rest: string } {
  const at = line.indexOf(': ');
  return at < 0 ? { intent: '', rest: line } : { intent: line.slice(0, at), rest: line.slice(at + 2) };
}

/** 집행이 차단으로 적은 전제 조건 — ON 패널이 막힌 까닭으로 맨 위에 둔다. */
export function blockedPrerequisites(a: LiveAccount): Prerequisite[] {
  return a.prerequisites.filter((p) => p.state === 'BLOCKED');
}
