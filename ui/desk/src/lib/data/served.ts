/**
 * 러너 조회가 보관본으로 답했는지(2026-10-22 — 19분 묵은 포트폴리오 위험이 아무 표시 없이 왔다). 서버(`surface_http/server.rs`
 * `mark_served`)는 요청 때 읽는 러너 모델에 헤더를 단다:
 * - `X-Stock-Served`: `fresh` · `stale` · `computed` · `uncached`
 * - `stale` 일 때 `X-Stock-Age-Ms`(계산 시작부터), `X-Stock-Stale-Waited: 1`(새 계산을 기다렸지만 제때 오지 않음),
 *   `X-Stock-Recompute-Error`(마지막 재계산이 답을 못 낸 까닭, encodeURIComponent).
 * 화면은 `stale` 만 "N초 전 값"으로 드러낸다 — 봉투 본문은 ETag 가 묶은 스냅샷이라 헤더로 온다.
 */

export interface ServedInfo {
  state: 'stale';
  age_ms: number | null;
  waited: boolean;
  failure: string | null;
}

function decode(text: string): string {
  try {
    return decodeURIComponent(text);
  } catch {
    return text;
  }
}

/** 응답 헤더에서 보관본 표시를 읽는다(보관본이 아니면 null). */
export function parseServed(headers: Pick<Headers, 'get'>): ServedInfo | null {
  if (headers.get('X-Stock-Served') !== 'stale') return null;
  const age = headers.get('X-Stock-Age-Ms');
  const ageMs = age !== null && /^\d+$/.test(age.trim()) ? Number(age.trim()) : null;
  const failure = headers.get('X-Stock-Recompute-Error');
  return { state: 'stale', age_ms: ageMs, waited: headers.get('X-Stock-Stale-Waited') === '1', failure: failure === null ? null : decode(failure) };
}

/** "37초 전 값 — 새 계산을 기다렸지만 제때 오지 않음 · 재계산 실패: …" */
export function servedLine(info: ServedInfo | null | undefined): string | null {
  if (!info) return null;
  const sec = info.age_ms === null ? null : Math.round(info.age_ms / 1000);
  const age = sec === null ? '보관된 이전 값' : sec >= 120 ? `${Math.round(sec / 60)}분 전 값` : `${sec}초 전 값`;
  const parts = [info.waited ? '새 계산을 기다렸지만 제때 오지 않음' : '새 계산 중', info.failure ? `재계산 실패: ${info.failure}` : null].filter(Boolean);
  return `${age} — ${parts.join(' · ')}`;
}
