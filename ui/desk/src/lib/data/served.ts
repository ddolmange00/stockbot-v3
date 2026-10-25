/**
 * 러너 조회가 보관본으로 답했는지(2026-10-22 — 19분 묵은 포트폴리오 위험이 아무 표시 없이 왔다). 서버(`surface_http/server.rs`
 * `mark_served`)는 요청 때 읽는 러너 모델에 헤더를 단다:
 * - `X-Stock-Served`: `fresh` · `stale` · `computed` · `uncached`
 * - `stale` 일 때 `X-Stock-Age-Ms`(계산 시작부터), `X-Stock-Recompute-Error`(마지막 재계산이 답을 못 낸 까닭, 한국어, encodeURIComponent).
 * 보관본은 기다림 없이 바로 오고 새 계산은 뒤에서 돈다(FIX-1025 E20).
 * 화면은 `stale` 만 "N초 전 값"으로 드러낸다 — 봉투 본문은 ETag 가 묶은 스냅샷이라 헤더로 온다.
 */

export interface ServedInfo {
  state: 'stale';
  age_ms: number | null;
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
  return { state: 'stale', age_ms: ageMs, failure: failure === null ? null : decode(failure) };
}

/** 보관본으로 답한 조회의 화면 이름(주소는 보이지 않는다 — FIX-1025 E13). 모르는 주소는 "데스크 조회 한 곳". */
const READ_NAME: Readonly<Record<string, string>> = {
  'runtime/portfolio': '포트폴리오',
  'runtime/portfolio-risk': '포트폴리오 위험',
  'runtime/scenario-board': '시나리오 판',
  'runtime/alert-feed': '알림',
  'runtime/holding-events': '보유 종목 일정',
  'runtime/candidate': '후보 상세',
  'runtime/position': '포지션 상세',
  'runtime/lane': '레인',
  'runtime/instrument': '종목의 러너 기록',
  'runtime/sell-slots': '매도 자리',
  'runtime/gates': '관문',
  'runtime/auto': '자동매매',
  'runtime/account': '계좌',
  lists: '목록',
  interest: '관심 종목',
  'alerts/mutes': '알림 끄기',
  setups: '셋업',
  scenario: '시나리오',
  'instrument/plan': '종목 계획',
  'instrument/outlook': '종목 전망',
  'instrument/chart': '차트',
};

export function readName(path: string): string {
  const key = path.replace(/^.*\/api\/v1\//, '').replace(/[?#].*$/, '');
  return READ_NAME[key] ?? '데스크 조회 한 곳';
}

/** 이보다 새 보관본은 "지난 값"으로 세지 않는다 — 서버는 매 요청 보관본을 바로 주고 뒤에서 다시 계산하므로(FIX-1025 E20) 몇 초 묵은
 * 값에 늘 표지가 붙었다(정민님 10-26 폰: 상단 "지난 값 3" 이 항상 떠 있음). 재계산 실패는 나이와 무관하게 드러낸다. */
export const STALE_SHOWN_MS = 60_000;

/** "2분 전 값 — 새 계산 중" · "19분 전 값 — 재계산 실패: …" · 1분 안 된 보관본(실패 없음)은 null. */
export function servedLine(info: ServedInfo | null | undefined): string | null {
  if (!info) return null;
  if (!info.failure && info.age_ms !== null && info.age_ms < STALE_SHOWN_MS) return null;
  const sec = info.age_ms === null ? null : Math.round(info.age_ms / 1000);
  const age = sec === null ? '보관된 이전 값' : sec >= 120 ? `${Math.round(sec / 60)}분 전 값` : `${sec}초 전 값`;
  return `${age} — ${info.failure ? `재계산 실패: ${info.failure}` : '새 계산 중'}`;
}
