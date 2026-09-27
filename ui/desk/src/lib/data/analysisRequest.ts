/**
 * plan/UI.md §19.1 종목분석 생성 요청 — `ui.analysis_request.v1` 타입·가드와 요청 함수.
 *
 * - 저장된 분석이 없거나 오래됐는가(`stored.needs_request`), 요청이 어디에 있나(대기 순번 · 시작 · 끝 · 실패 사유),
 *   처리 작업이 돌고 있나(`worker`)는 전부 서버가 정한다. 화면은 그대로 그린다.
 * - 쓰기는 `POST /api/v1/analysis/request {market, symbol}` 하나 — 매매 명령이 아니다(주문·계좌 없음). 같은 출처 페이지 +
 *   JSON + 서버가 GET 으로 준 토큰(`X-Desk-Token`)이 없으면 서버가 거절한다. 같은 종목이 대기·진행 중이면 서버가 하나로 합친다.
 * - Worker 캐시를 거치지 않는다(요청과 그 진행은 캐시 대상이 아니다).
 */
import {
  ContractError,
  fail,
  has,
  intOrNull,
  num,
  obj,
  oneOf,
  parseEnvelope,
  str,
  strOrNull,
  timeOrNull,
  type Envelope,
  type Obj,
} from './guard';

export const ANALYSIS_REQUEST_SCHEMA = 'ui.analysis_request.v1' as const;
export const STORED_STATUSES = ['MISSING', 'FRESH', 'STALE', 'UNREADABLE'] as const;
export const REQUEST_STATES = ['QUEUED', 'RUNNING', 'DONE', 'FAILED', 'EXPIRED'] as const;
export const ANSWERS = ['CREATED', 'MERGED'] as const;
export type RequestState = (typeof REQUEST_STATES)[number];

export interface AnalysisRequestData {
  market: 'KR' | 'US';
  symbol: string;
  /** 지금 이 화면에서 요청할 수 있나(아니면 `blank_reason`). */
  requestable: boolean;
  blank_reason: string | null;
  csrf_token: string | null;
  stored: {
    status: (typeof STORED_STATUSES)[number];
    pit_cutoff: string | null;
    stale_after_hours: number;
    /** 서버 판정 — 없거나 오래돼 새 분석이 필요하다. */
    needs_request: boolean;
    blank_reason: string | null;
  };
  /** 이 종목의 마지막 요청(없으면 null). */
  request: {
    request_id: string;
    state: RequestState;
    requested_at: string | null;
    started_at: string | null;
    completed_at: string | null;
    /** 대기 중일 때만 — 1 = 다음 차례. */
    queue_position: number | null;
    failure_reason: string | null;
    expired_blank_reason: string | null;
    analysis_id: string | null;
  } | null;
  queue: { queued: number; running: number; window_hours: number };
  worker: { checked_at: string | null; silent: boolean; blank_reason: string | null };
  /** POST 응답에서만 — 새 요청(CREATED)인가, 대기·진행 중인 요청에 합쳤나(MERGED). */
  answer: (typeof ANSWERS)[number] | null;
  limits: { rate_max: number; rate_window_ms: number; queue_max: number; body_max_bytes: number; window_hours: number };
}

export type AnalysisRequestEnvelope = Envelope<typeof ANALYSIS_REQUEST_SCHEMA, AnalysisRequestData>;

function bool(value: unknown, path: string): boolean {
  if (typeof value !== 'boolean') fail(path, '불리언', value);
  return value;
}

function market(value: unknown, path: string): 'KR' | 'US' {
  return oneOf(value, path, ['KR', 'US'] as const);
}

function request(value: unknown, path: string): AnalysisRequestData['request'] {
  if (value === null) return null;
  const o = obj(value, path);
  const s = (k: string) => strOrNull(has(o, k, path), `${path}.${k}`);
  const t = (k: string) => timeOrNull(has(o, k, path), `${path}.${k}`);
  const state = oneOf(has(o, 'state', path), `${path}.state`, REQUEST_STATES);
  const position = intOrNull(has(o, 'queue_position', path), `${path}.queue_position`);
  if (state === 'QUEUED' && position === null) fail(`${path}.queue_position`, 'QUEUED 이면 순번', position);
  const failure = s('failure_reason');
  if (state === 'FAILED' && failure === null) fail(`${path}.failure_reason`, 'FAILED 이면 사유', failure);
  return {
    request_id: str(has(o, 'request_id', path), `${path}.request_id`),
    state,
    requested_at: t('requested_at'),
    started_at: t('started_at'),
    completed_at: t('completed_at'),
    queue_position: position,
    failure_reason: failure,
    expired_blank_reason: s('expired_blank_reason'),
    analysis_id: s('analysis_id'),
  };
}

export function parseAnalysisRequestData(value: unknown, path: string): AnalysisRequestData {
  const o = obj(value, path);
  const so = obj(has(o, 'stored', path), `${path}.stored`);
  const sp = `${path}.stored`;
  const qo = obj(has(o, 'queue', path), `${path}.queue`);
  const qp = `${path}.queue`;
  const wo = obj(has(o, 'worker', path), `${path}.worker`);
  const wp = `${path}.worker`;
  const lo = obj(has(o, 'limits', path), `${path}.limits`);
  const lp = `${path}.limits`;
  const answer = has(o, 'answer', path);
  const requestable = bool(has(o, 'requestable', path), `${path}.requestable`);
  const blank = strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`);
  if (!requestable && blank === null) fail(`${path}.blank_reason`, '요청할 수 없으면 사유', blank);
  return {
    market: market(has(o, 'market', path), `${path}.market`),
    symbol: str(has(o, 'symbol', path), `${path}.symbol`),
    requestable,
    blank_reason: blank,
    csrf_token: strOrNull(has(o, 'csrf_token', path), `${path}.csrf_token`),
    stored: {
      status: oneOf(has(so, 'status', sp), `${sp}.status`, STORED_STATUSES),
      pit_cutoff: timeOrNull(has(so, 'pit_cutoff', sp), `${sp}.pit_cutoff`),
      stale_after_hours: num(has(so, 'stale_after_hours', sp), `${sp}.stale_after_hours`),
      needs_request: bool(has(so, 'needs_request', sp), `${sp}.needs_request`),
      blank_reason: strOrNull(has(so, 'blank_reason', sp), `${sp}.blank_reason`),
    },
    request: request(has(o, 'request', path), `${path}.request`),
    queue: {
      queued: num(has(qo, 'queued', qp), `${qp}.queued`),
      running: num(has(qo, 'running', qp), `${qp}.running`),
      window_hours: num(has(qo, 'window_hours', qp), `${qp}.window_hours`),
    },
    worker: {
      checked_at: timeOrNull(has(wo, 'checked_at', wp), `${wp}.checked_at`),
      silent: bool(has(wo, 'silent', wp), `${wp}.silent`),
      blank_reason: strOrNull(has(wo, 'blank_reason', wp), `${wp}.blank_reason`),
    },
    answer: answer === null ? null : oneOf(answer, `${path}.answer`, ANSWERS),
    limits: {
      rate_max: num(has(lo, 'rate_max', lp), `${lp}.rate_max`),
      rate_window_ms: num(has(lo, 'rate_window_ms', lp), `${lp}.rate_window_ms`),
      queue_max: num(has(lo, 'queue_max', lp), `${lp}.queue_max`),
      body_max_bytes: num(has(lo, 'body_max_bytes', lp), `${lp}.body_max_bytes`),
      window_hours: num(has(lo, 'window_hours', lp), `${lp}.window_hours`),
    },
  };
}

export function parseAnalysisRequest(raw: unknown): AnalysisRequestEnvelope {
  return parseEnvelope(raw, ANALYSIS_REQUEST_SCHEMA, parseAnalysisRequestData);
}

// ─────────────────────────────── 요청 ───────────────────────────────

/** 서버의 JSON 오류(`error_code`·`error`) 또는 연결 실패(status 0). */
export interface RequestError {
  status: number;
  code: string;
  message: string;
}

export type Result<T> = { ok: true; value: T; status: number } | { ok: false; error: RequestError };

async function readError(res: Response): Promise<RequestError> {
  try {
    const body = obj(await res.json(), '$') as Obj;
    return { status: res.status, code: String(body.error_code ?? res.status), message: String(body.error ?? res.statusText) };
  } catch {
    return { status: res.status, code: String(res.status), message: res.statusText || '응답 본문 없음' };
  }
}

async function call(url: string, init: RequestInit): Promise<Result<AnalysisRequestEnvelope>> {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), 10_000);
  try {
    const res = await fetch(url, { ...init, signal: ctrl.signal, cache: 'no-store', credentials: 'same-origin' });
    if (!res.ok) return { ok: false, error: await readError(res) };
    return { ok: true, value: parseAnalysisRequest(await res.json()), status: res.status };
  } catch (e) {
    const message = e instanceof Error ? e.message : String(e);
    const code = ctrl.signal.aborted ? 'TIMEOUT' : e instanceof ContractError ? 'CONTRACT' : 'NETWORK';
    return { ok: false, error: { status: 0, code, message } };
  } finally {
    clearTimeout(timer);
  }
}

export function fetchAnalysisRequest(m: 'KR' | 'US', symbol: string): Promise<Result<AnalysisRequestEnvelope>> {
  return call(`/api/v1/analysis/request?market=${m}&symbol=${encodeURIComponent(symbol)}`, { method: 'GET' });
}

export function postAnalysisRequest(token: string, m: 'KR' | 'US', symbol: string): Promise<Result<AnalysisRequestEnvelope>> {
  return call('/api/v1/analysis/request', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'X-Desk-Token': token },
    body: JSON.stringify({ market: m, symbol }),
  });
}
