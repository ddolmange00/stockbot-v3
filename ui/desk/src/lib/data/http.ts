/**
 * 메인 스레드 요청 공통 계층 — Worker 를 거치지 않는 요청(종목분석 생성 요청 · 종합 전망 · 운영 명령)이 같은 규칙으로 묻는다.
 *
 * 규칙(Worker 의 한 번 조회 `fetchOnce` 와 같다):
 * - 제한 시간: 기본 `REQUEST_TIMEOUT_MS`(10초), 서버가 계산하는 무거운 조회만 호출자가 늘린다(종합 전망 20초).
 * - 자동 재시도: GET 만, 연결 실패 · 5xx · 408 · 429 를 `ONE_SHOT_RETRIES` 번까지 지수 백오프로. 제한 시간 초과·4xx·계약 불일치는
 *   재시도하지 않는다(화면의 [다시]). 쓰기(POST)는 어떤 경우에도 저절로 다시 보내지 않는다 — 같은 요청이 두 번 가지 않게.
 * - 실패는 `{status, code, message}` — 서버 JSON 오류(`error_code`·`error`)는 그대로, 연결·시간 초과·계약 불일치는 status 0.
 */
import { ContractError, obj, type Obj } from './guard';
import { backoffDelay, isRetryableStatus, ONE_SHOT_RETRIES, REQUEST_TIMEOUT_MS } from './protocol';
import { parseServed, type ServedInfo } from './served';

/** 보관본 답(`X-Stock-Served: stale`)을 받는 곳 — 셸(`client.svelte.ts`)이 등록한다. 현재 값이면 `null` 로 부른다. */
let servedListener: ((url: string, served: ServedInfo | null) => void) | null = null;
export function onServed(listener: (url: string, served: ServedInfo | null) => void): void {
  servedListener = listener;
}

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

export interface RequestOptions {
  /** 제한 시간(ms) — 기본 `REQUEST_TIMEOUT_MS`. */
  timeoutMs?: number;
  /** 테스트용 — 재시도 대기. */
  sleep?: (ms: number) => Promise<void>;
  /** 테스트용 — fetch 대체. */
  fetcher?: typeof fetch;
}

const wait = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

async function once<T>(url: string, init: RequestInit, parse: (raw: unknown) => T, timeoutMs: number, fetcher: typeof fetch): Promise<Result<T>> {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), timeoutMs);
  try {
    const res = await fetcher(url, { ...init, signal: ctrl.signal, cache: 'no-store', credentials: 'same-origin' });
    if (!res.ok) return { ok: false, error: await readError(res) };
    const value = parse(await res.json());
    if ((init.method ?? 'GET').toUpperCase() === 'GET') servedListener?.(url, parseServed(res.headers));
    return { ok: true, value, status: res.status };
  } catch (e) {
    // 연결 끊김·시간 초과·응답이 계약과 다름 — 어느 것도 "서버가 거절했다"가 아니다(status 0).
    if (ctrl.signal.aborted) return { ok: false, error: { status: 0, code: 'TIMEOUT', message: `${Math.round(timeoutMs / 1000)}초 안에 응답이 없음` } };
    if (e instanceof ContractError) return { ok: false, error: { status: 0, code: 'CONTRACT', message: `서버 응답을 화면이 읽지 못함 — ${e.message}` } };
    return { ok: false, error: { status: 0, code: 'NETWORK', message: '데스크 서버에 연결되지 않음' } };
  } finally {
    clearTimeout(timer);
  }
}

/** 재시도할 실패인가 — 연결 실패 · 5xx · 408 · 429(제한 시간 초과·계약 불일치·그 밖 4xx 는 아님). */
export function retryable(error: RequestError): boolean {
  if (error.status === 0) return error.code === 'NETWORK';
  return isRetryableStatus(error.status);
}

/** JSON 요청 한 번(GET 은 규칙대로 자동 재시도). */
export async function requestJson<T>(url: string, init: RequestInit, parse: (raw: unknown) => T, opts: RequestOptions = {}): Promise<Result<T>> {
  const timeoutMs = opts.timeoutMs ?? REQUEST_TIMEOUT_MS;
  const fetcher = opts.fetcher ?? fetch;
  const sleep = opts.sleep ?? wait;
  const isGet = (init.method ?? 'GET').toUpperCase() === 'GET';
  let got = await once(url, init, parse, timeoutMs, fetcher);
  for (let attempt = 1; isGet && !got.ok && attempt <= ONE_SHOT_RETRIES && retryable(got.error); attempt++) {
    await sleep(backoffDelay(attempt));
    got = await once(url, init, parse, timeoutMs, fetcher);
  }
  return got;
}
