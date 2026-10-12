/**
 * 진행 표시 공통 규칙 — 화면 어디서든 "멈춘 게 아니라 진행 중"을 같은 말로 적는다.
 *
 * - 요청이 1초(`SLOW_MS`)를 넘기면 그 자리에 "불러오는 중 · N초"(또는 "생성 중 · N초")를 적는다. 그 전에는 골격만(깜빡임 없음).
 * - 5초(`LATE_MS`)를 넘기면 "· 늦어짐"을 덧붙인다 — 제한 시간(`REQUEST_TIMEOUT_MS`)에 닿으면 실패 사유 + [다시]로 바뀐다.
 * - 실패 문구의 머리는 원인 종류를 사용자 말로(`failureHead`) — HTTP 코드는 툴팁으로만.
 * 값을 만들지 않는다: 경과 시간은 이 화면이 요청을 보낸 시각(또는 서버가 준 요청 시각)부터 잰다.
 */
import type { FetchError, FetchErrorKind } from './protocol';

/** 이보다 오래 걸리면 경과 시간을 적는다. */
export const SLOW_MS = 1_000;
/** 이보다 오래 걸리면 "늦어짐"을 덧붙인다. */
export const LATE_MS = 5_000;

/** 경과 시간 한 토막 — 1초 미만은 빈 문자열, 60초 이상은 "1분 5초". */
export function elapsedText(ms: number): string {
  if (!Number.isFinite(ms) || ms < SLOW_MS) return '';
  const s = Math.floor(ms / 1000);
  if (s < 60) return `${s}초`;
  const m = Math.floor(s / 60);
  const r = s % 60;
  return r ? `${m}분 ${r}초` : `${m}분`;
}

/**
 * 진행 한 줄 — `label` 불러오는 중 · 3초 · 늦어짐 / `label` 생성 중 · 대기 2번째 · 12초.
 * 1초 전에는 null(골격만 보인다). `always` 면 1초 전에도 동사까지는 적는다(서버가 "생성 중"이라고 알려 준 상태).
 */
export function progressText(
  opts: { label?: string | null; verb?: string; detail?: string | null; elapsedMs: number; always?: boolean },
): string | null {
  const { label = null, verb = '불러오는 중', detail = null, elapsedMs, always = false } = opts;
  const t = elapsedText(elapsedMs);
  if (!t && !always) return null;
  const parts = [`${label ? `${label} ` : ''}${verb}`];
  if (detail) parts.push(detail);
  if (t) parts.push(t);
  if (elapsedMs >= LATE_MS && verb === '불러오는 중') parts.push('늦어짐');
  return parts.join(' · ');
}

const HEAD: Record<FetchErrorKind, string> = {
  network: '연결 안 됨',
  timeout: '응답 없음',
  http: '서버 오류',
  not_found: '찾지 못함',
  contract: '형식 불일치',
  parse: '형식 불일치',
  worker: '화면 오류',
};

/**
 * 실패 사유 한 문장(사용자 말). 연결·제한 시간·형식 불일치는 원문(스택·JSON 경로)을 툴팁으로 돌리고 짧게 적는다.
 * 서버가 준 사유(HTTP 오류 본문의 error)는 그대로 둔다.
 */
export function failureText(error: Pick<FetchError, 'kind' | 'message'>): string {
  switch (error.kind) {
    case 'network':
      return '데스크 서버에 연결되지 않음';
    case 'timeout':
      return '제한 시간 안에 응답이 없음';
    case 'contract':
    case 'parse':
      return '서버 응답을 화면이 읽지 못함';
    default:
      return error.message;
  }
}

/** 실패 머리말(사용자 말). 4xx 는 "요청 거절", 5xx 는 "서버 오류". */
export function failureHead(error: Pick<FetchError, 'kind' | 'status'>): string {
  if (error.kind === 'http' && error.status !== null && error.status >= 400 && error.status < 500) return '요청 거절';
  return HEAD[error.kind];
}
