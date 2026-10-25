/**
 * 조치 요청 제목(`ui.safety.v1 owner_requests.items[]`) — 서버 제목이 운영 용어(원천 시스템 약어 · 파일 형식)로 온 요청은 같은 사실을
 * 트레이더 말로 옮긴다(2026-10-26 정민님 폰 점검). 모르는 요청은 서버 제목 그대로, 제목이 없으면 그렇다고.
 */
const PLAIN: Readonly<Record<string, string>> = {
  KRX_MDC_SHORT_BALANCE_RECOLLECT: '공매도 잔고 자료 다시 받기 — 거래소 정보데이터시스템 로그인 필요',
};

export function requestTitle(id: string | null, title: string | null): string | null {
  return (id !== null && PLAIN[id]) || title;
}
