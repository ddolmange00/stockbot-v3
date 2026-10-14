/**
 * 실거래 계좌(STAGE-BOUNDARIES §9-6 ③) — `ui.runtime_live_accounts.v1`(`/api/v1/runtime/live-accounts`).
 *
 * 배포가 선언한 실거래(토스) 계좌마다 실거래 집행이 상태 파일에 적은 것: 거래처 상태, 켜기(ON) 판독과 그 명령 · 시각, 켜기 전제
 * 조건 여섯(집행이 적은 차단 목록 그대로 — 러너가 실거래 켜기를 거부하는 목록과 같다), 신규 위험 가능, 증권사 현금 · 응답, 예비 손절.
 * 화면은 판정하지 않는다: 전제 조건의 충족 여부도, 켜짐 · 꺼짐도 서버가 집행 파일에서 옮긴 값이다.
 */
import { boolOrNull, fail, has, list, obj, oneOf, oneOfOrNull, parseEnvelope, str, strOrNull, timeOrNull, type Envelope, type Obj } from '../../data/guard';
import { decimal } from '../../data/runtime';
import { parseBrokerCash, type BrokerCash } from './paper';

export const LIVE_ACCOUNTS_SCHEMA = 'ui.runtime_live_accounts.v1';
/** 모델 전체의 선언 상태. */
export const LIVE_STATUSES = ['DECLARED', 'NOT_DECLARED', 'NOT_CONFIGURED', 'UNREADABLE'] as const;
/** 전제 조건 한 줄 — 집행이 차단으로 적음 · 적지 않음 · 판정 못 함(거래처가 열리지 않음 · 파일 없음). */
export const PREREQUISITE_STATES = ['MET', 'BLOCKED', 'NOT_JUDGED'] as const;
/** 집행이 읽은 계좌의 켜기(사람 명령 원장의 실거래 승인). */
export const APPROVALS = ['ON', 'OFF', 'UNREADABLE'] as const;
export const LIVE_FRESHNESS = ['FRESH', 'STALE', 'NOT_JUDGED'] as const;

export interface Prerequisite {
  /** 레지스트리 코드(LIVE_VENUE_UNDECLARED …) — 화면 말은 사유 사전. */
  code: string;
  state: (typeof PREREQUISITE_STATES)[number];
  blank_reason: string | null;
}

export interface LiveAccount {
  account_id: string;
  market: 'KR' | 'US';
  currency: string;
  venue: string;
  fee_schedule: string;
  declared_by: string;
  /** 계좌 설정의 1회 신규 위험 상한(금액, 10진 문자열). */
  order_notional_cap: string;
  /** 계좌 설정의 하루 신규 위험 상한(한국 날짜 기준). */
  daily_new_risk_cap: string;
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
  backup_stops: number | null;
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
  /** 켜기 전제 조건 코드 — 거래처를 여는 두 확인(격리 계정 · 설정 파일 권한) 다음 집행의 켜기 차단 여섯, 그 순서. */
  prerequisites: string[];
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

function parsePrerequisite(value: unknown, path: string): Prerequisite {
  const o = obj(value, path);
  return {
    code: str(has(o, 'code', path), `${path}.code`),
    state: oneOf(has(o, 'state', path), `${path}.state`, PREREQUISITE_STATES),
    blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
  };
}

function parseLiveAccount(value: unknown, path: string): LiveAccount {
  const o = obj(value, path);
  const s = (k: string) => strOrNull(has(o, k, path), `${path}.${k}`);
  const b = (k: string) => boolOrNull(has(o, k, path), `${path}.${k}`);
  const t = (k: string) => timeOrNull(has(o, k, path), `${path}.${k}`);
  const stops = has(o, 'backup_stops', path);
  return {
    account_id: str(has(o, 'account_id', path), `${path}.account_id`),
    market: oneOf(has(o, 'market', path), `${path}.market`, ['KR', 'US'] as const),
    currency: str(has(o, 'currency', path), `${path}.currency`),
    venue: str(has(o, 'venue', path), `${path}.venue`),
    fee_schedule: str(has(o, 'fee_schedule', path), `${path}.fee_schedule`),
    declared_by: str(has(o, 'declared_by', path), `${path}.declared_by`),
    order_notional_cap: decimal(has(o, 'order_notional_cap', path), `${path}.order_notional_cap`),
    daily_new_risk_cap: decimal(has(o, 'daily_new_risk_cap', path), `${path}.daily_new_risk_cap`),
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

/** 계좌 하나의 켜기 판정 요약 — 서버 값 그대로 고른다(새 판정을 만들지 않는다): 켜짐 · 꺼짐 · 읽지 못함 · 집행 미보고. */
export function approvalOf(a: LiveAccount): 'ON' | 'OFF' | 'UNREADABLE' | 'NOT_REPORTED' {
  return a.approval ?? 'NOT_REPORTED';
}

/** 집행이 차단으로 적은 전제 조건 — ON 패널이 막힌 까닭으로 맨 위에 둔다. */
export function blockedPrerequisites(a: LiveAccount): Prerequisite[] {
  return a.prerequisites.filter((p) => p.state === 'BLOCKED');
}
