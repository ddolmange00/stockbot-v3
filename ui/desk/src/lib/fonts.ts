/**
 * 셸 서체 준비 — 셸을 그리기 전에 셸 글자에 필요한 서체(Pretendard 가변 동적 서브셋 · JetBrains Mono)를 먼저 받는다.
 * 대체 서체로 그렸다가 서체가 도착해 글자 폭이 바뀌며 배치가 움직이는 일(§11 CLS 0 — 서체 로드 포함)을 막는다.
 * 기다림은 스플래시가 가리고, 상한(기본 700ms)을 넘으면 그대로 그린다. 페이지 본문 글자의 서브셋은 그 뒤에 받고,
 * 스플래시는 서체 적용이 끝난 뒤(최대 300ms) 걷힌다(Splash.svelte).
 */
import { PAGES } from './nav';

/** 셸 고정 문구(상단 바·주의 띠·레일·자리표시·점검 줄) — 필요한 한글 서브셋을 미리 고르는 데만 쓴다. */
const UI_TEXT =
  '종목·페이지 검색 요청 계약 공백 세션 모드 주문 정상 주의 확인 중 확인됨 경보 조치 요청 스냅샷 외 건 자세히 ' +
  '마지막 수신값 포함 최신 기준 초과 연결 끊김 as-of 없음 초 분 시간 일 전 방금 접기 펼치기 ' +
  '이 서브탭의 질문 페이지 질문 단계 에서 연결 완료 조건 데이터 누르면 비어 있음 사유 미제공 다시 시도 ' +
  '자동 재시도 안 함 후 갱신 실패 지수 항목 없음 본문으로 건너뛰기 더보기 변경 스트림 표면 러너 가동 정지 ' +
  '계좌 동기화 응답 대기 계속 진행 아무 키나 누르면 건너뜁니다 미지원 국장 미장 브라우저 시계 기준 ' +
  '정규 마감 주간 프리 애프터 미상 데이터 임포터 상태 등락 일봉 종가 거래일 야간선물';

export function shellText(): string {
  const nav = PAGES.flatMap((p) => [p.label, p.short, p.question, ...p.tabs.map((t) => t.label)]).join(' ');
  return `${nav} ${UI_TEXT} ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz 0123456789`;
}

export function loadShellFonts(capMs = 700): Promise<void> {
  if (!('fonts' in document)) return Promise.resolve();
  const text = shellText();
  const loads = [
    // 가변 서체라 한 서브셋 파일이 모든 굵기를 가진다 — 400 으로 받으면 600·700 도 같은 파일이다.
    document.fonts.load('400 15px "Pretendard Variable"', text),
    document.fonts.load('400 13px "JetBrains Mono"', 'A0'),
    document.fonts.load('500 13px "JetBrains Mono"', 'A0'),
    document.fonts.load('600 13px "JetBrains Mono"', 'A0'),
  ];
  return Promise.race([
    Promise.allSettled(loads).then(() => undefined),
    new Promise<void>((resolve) => setTimeout(resolve, capMs)),
  ]);
}
