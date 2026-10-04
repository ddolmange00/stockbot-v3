/**
 * 자동매매 · 모의투자 탭의 계약 몫(2026-10-04 대표님 "자동매매 페이지 안에 탭 하나 신설해서 모의투자 현황").
 *
 * 원천 = §16 `ui.runtime_account.v1` 그대로. 서버가 시장마다 `accounts[]`(계좌 · 실행 장소 `venue_kind` · 저장된 실행 모드와 그 근거)를
 * 싣고, `?account=` 로 그 계좌의 장부를 요청 때 읽는다. 이 파일은 그 필드를 읽기만 한다 — 어느 계좌가 모의 계좌인지는 서버의
 * `venue_kind`(실행 모드 저장값에서 정함) 그대로이고, 이름 모양으로 추측하지 않는다. 브로커 쪽 값(주문가능현금 · 브로커 주문번호 ·
 * 브로커에만 있는 주문 · 장부 불일치)은 서버가 자리를 선언하고 값이 없으면 `null` + `gaps[]` 사유를 보낸다 — 화면은 그 줄만 그린다.
 * Shadow 대 모의 비교 수치는 백엔드 모델이 생길 때까지 싣지 않는다(화면 계산 금지).
 */
import { has, list, obj, opt, str, strOrNull, timeOrNull, type Obj } from '../../data/guard';
import { parseRuntimeAccount, type RuntimeAccountEnvelope, type RuntimeMarket } from '../../data/runtime';
import { say } from '../../glossary';

/** 모의투자 계좌의 실행 장소(서버 `venue_kind`). */
export const PAPER_VENUE = 'KIS_PAPER';

/** 시장 계좌 한 줄(`accounts[]`). */
export interface VenueAccount {
  market: RuntimeMarket;
  account_id: string;
  venue_kind: string;
  execution_mode: string | null;
  execution_mode_source: string | null;
  blank_reason: string | null;
}

/** 브로커 쪽 값의 자리(`broker`) — 모의·실계좌만, Shadow 장부는 `null`. */
export interface BrokerBlock {
  broker_cash: string | null;
  broker_cash_as_of: string | null;
  broker_order_id: unknown;
  unknown_orders: unknown;
  reconcile_divergence: unknown;
}

/** 계좌 선택 몫 — `accounts` 가 없으면(이 필드를 싣기 전 서버) `null`. */
export interface AccountSelection {
  account_id: string | null;
  accounts: VenueAccount[] | null;
  broker: BrokerBlock | null;
  broker_blank_reason: string | null;
}

function parseVenueAccount(market: RuntimeMarket) {
  return (value: unknown, path: string): VenueAccount => {
    const o = obj(value, path);
    return {
      market,
      account_id: str(has(o, 'account_id', path), `${path}.account_id`),
      venue_kind: str(has(o, 'venue_kind', path), `${path}.venue_kind`),
      execution_mode: strOrNull(has(o, 'execution_mode', path), `${path}.execution_mode`),
      execution_mode_source: strOrNull(has(o, 'execution_mode_source', path), `${path}.execution_mode_source`),
      blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
    };
  };
}

function parseBroker(value: unknown, path: string): BrokerBlock | null {
  if (value === null || value === undefined) return null;
  const o: Obj = obj(value, path);
  return {
    broker_cash: strOrNull(has(o, 'broker_cash', path), `${path}.broker_cash`),
    broker_cash_as_of: timeOrNull(has(o, 'broker_cash_as_of', path), `${path}.broker_cash_as_of`),
    broker_order_id: has(o, 'broker_order_id', path),
    unknown_orders: has(o, 'unknown_orders', path),
    reconcile_divergence: has(o, 'reconcile_divergence', path),
  };
}

/** 봉투 원문의 계좌 선택 몫(§16 가드가 버리는 필드라 여기서 따로 읽는다). */
export function parseSelection(raw: unknown, market: RuntimeMarket): AccountSelection {
  const data = obj(has(obj(raw, '$'), 'data', '$'), '$.data');
  const accounts = opt(data, 'accounts');
  return {
    account_id: strOrNull(opt(data, 'account_id') ?? null, '$.data.account_id'),
    accounts: accounts === undefined || accounts === null ? null : list(accounts, '$.data.accounts', parseVenueAccount(market)),
    broker: parseBroker(opt(data, 'broker'), '$.data.broker'),
    broker_blank_reason: strOrNull(opt(data, 'broker_blank_reason') ?? null, '$.data.broker_blank_reason'),
  };
}

/** 계좌 하나의 장부 응답 — §16 가드 + 계좌 선택 몫. */
export interface PaperBook {
  env: RuntimeAccountEnvelope;
  selection: AccountSelection;
}

export function parsePaperBook(raw: unknown): PaperBook {
  const env = parseRuntimeAccount(raw);
  return { env, selection: parseSelection(raw, env.data.market) };
}

/** 시장 계좌 목록 응답(기본 = 그 시장 Shadow 계좌의 모델) — 목록만 쓴다. */
export function parseAccountList(raw: unknown): AccountSelection {
  const env = parseRuntimeAccount(raw);
  return parseSelection(raw, env.data.market);
}

/** `ui.runtime_account.v1` 주소 — `account` 가 있으면 그 계좌(요청 때 읽음). */
export function accountPath(market: RuntimeMarket, account?: string): string {
  const q = new URLSearchParams({ market });
  if (account !== undefined) q.set('account', account);
  return `/api/v1/runtime/account?${q}`;
}

/** 두 시장 목록에서 모의투자 계좌(서버 `venue_kind` 가 KIS_PAPER)만, 시장 순서대로. */
export function paperAccounts(lists: readonly (readonly VenueAccount[])[]): VenueAccount[] {
  return lists.flat().filter((a) => a.venue_kind === PAPER_VENUE);
}

/** 실행 장소를 서버가 정하지 못한 계좌(사유는 서버 값) — 모의 계좌일 수도 있어 숨기지 않는다. */
export function undeterminedAccounts(lists: readonly (readonly VenueAccount[])[]): VenueAccount[] {
  return lists.flat().filter((a) => a.venue_kind === 'UNKNOWN');
}

const VENUE_WORD: Readonly<Record<string, string>> = {
  SHADOW: 'Shadow 가상 장부',
  KIS_PAPER: 'KIS 모의투자',
  UNKNOWN: '실행 장소 미확인',
};

/** 실행 장소 자연어 — 모르는 값은 실행 모드 용어집, 그것도 없으면 코드 그대로. */
export function venueWord(kind: string): string {
  return VENUE_WORD[kind] ?? say('execMode', kind, kind);
}

const MODE_SOURCE_WORD: Readonly<Record<string, string>> = {
  ORDERS: '이 계좌 주문 기록',
  RUNTIME_HEARTBEAT: '러너 heartbeat',
};

/** 실행 모드를 정한 근거 자연어. */
export function modeSourceWord(source: string | null): string | null {
  return source === null ? null : (MODE_SOURCE_WORD[source] ?? source);
}

/** 계좌 선택 칩의 키. */
export function accountKey(a: Pick<VenueAccount, 'market' | 'account_id'>): string {
  return `${a.market}|${a.account_id}`;
}

