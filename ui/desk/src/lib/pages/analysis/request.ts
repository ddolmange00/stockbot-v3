/**
 * 종목분석 생성 요청(§19.1)의 화면 한 줄 — 서버 값(`ui.analysis_request.v1`)을 문장으로 옮기기만 한다.
 * 분석이 필요한가(`stored.needs_request`), 요청이 어디 있나(대기 순번·시작·실패 사유), 처리 작업이 도는가는 서버가 정한다.
 */
import type { AnalysisRequestData } from '../../data/analysisRequest';
import { kstHm } from '../../format';

export type RequestLine =
  | { kind: 'none' }
  /** 생성 중 — `note` = 처리 작업이 확인되지 않을 때의 서버 사유. */
  | { kind: 'progress'; text: string; note: string | null; since: number | null }
  /** 실패 — `retry` = [다시 요청]을 보일 수 있나. */
  | { kind: 'failed'; text: string; retry: boolean };

/** 서버 시각(RFC 3339) → ms(없거나 읽을 수 없으면 null) — 진행 줄의 경과 시간 기준. */
function msOf(t: string | null): number | null {
  if (t === null) return null;
  const ms = Date.parse(t);
  return Number.isFinite(ms) ? ms : null;
}

/** 대기·진행 중인 요청이 있나(있으면 화면이 몇 초마다 다시 묻는다). */
export function requestActive(d: AnalysisRequestData | null): boolean {
  const state = d?.request?.state;
  return state === 'QUEUED' || state === 'RUNNING';
}

/**
 * 이 종목을 열었을 때 저절로 요청하나: 서버가 새 분석이 필요하다고 하고(없음·오래됨), 요청할 수 있고, 대기·진행 중인 요청이
 * 없고, 마지막 요청이 실패가 아니며(실패는 사유를 보이고 [다시 요청]을 기다린다), 이 세션에서 아직 요청하지 않았을 때.
 */
export function shouldAutoRequest(d: AnalysisRequestData | null, askedThisSession: boolean): boolean {
  if (!d || askedThisSession || !d.requestable || !d.stored.needs_request) return false;
  if (requestActive(d)) return false;
  return d.request?.state !== 'FAILED';
}

/** 화면 한 줄. `postError` = 이 화면이 보낸 요청이 거절·실패한 사유(서버 문장 그대로). */
export function requestLine(d: AnalysisRequestData | null, postError: string | null, nowMs: number): RequestLine {
  if (postError !== null) return { kind: 'failed', text: `분석 요청 실패 — ${postError}`, retry: d?.requestable ?? true };
  const r = d?.request ?? null;
  if (!d || !r) return { kind: 'none' };
  switch (r.state) {
    case 'QUEUED':
      return {
        kind: 'progress',
        text: `분석 생성 중 · 대기 ${r.queue_position ?? '?'}번째`,
        note: d.worker.silent ? d.worker.blank_reason : null,
        since: msOf(r.requested_at),
      };
    case 'RUNNING':
      return { kind: 'progress', text: `분석 생성 중${r.started_at ? ` · 시작 ${kstHm(r.started_at, nowMs)}` : ''}`, note: null, since: msOf(r.started_at ?? r.requested_at) };
    case 'FAILED':
      // 뒤에 다른 경로로 새 분석이 생겼으면 지난 실패는 보이지 않는다.
      if (!d.stored.needs_request) return { kind: 'none' };
      return { kind: 'failed', text: `분석 생성 실패 — ${r.failure_reason ?? '사유 없음'}`, retry: d.requestable };
    case 'EXPIRED':
      if (!d.stored.needs_request) return { kind: 'none' };
      return { kind: 'failed', text: r.expired_blank_reason ?? '분석 요청이 처리되지 않고 만료됨', retry: d.requestable };
    case 'DONE':
      return { kind: 'none' };
  }
}
