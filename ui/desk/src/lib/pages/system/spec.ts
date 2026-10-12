/** plan/UI.md §5.6 시스템 — "플랫폼·데이터·런타임을 믿어도 되나" */
import type { PageSpec } from '../types';

export const SYSTEM: PageSpec = {
  status: {
    summary: '상태 — 프로세스 토폴로지 + 부계통 램프',
    stage: 6,
    zones: [
      {
        name: '프로세스 연결도',
        content:
          '회로도처럼 그린 프로세스 연결도(ML-073): 대시보드 · Toss 폴러·소비자 · 러너 · Rust stock-runtime / stock-execd / stockctl / stock-surface — 선 위로 데이터 흐름 점이 움직이고 끊기면 멈춤',
        data: '/api/ops · /api/dev/status → ui.runtime_health.v1',
      },
      {
        name: '램프 행렬',
        content: '12칸 램프 행렬(ML-076): 러너·워치독·heartbeat·시세·표면 스냅샷·계좌 동기화·스키마 세대·디스크 등',
        data: 'ui.runtime_health.v1',
        popup: '램프 클릭 = 원인 드로어',
      },
    ],
    gaps: [
      {
        field: '전략 패키지 카드(패키지 id·버전·해시·개정 이력, ML-056 표제란)',
        reason: 'Rust 레지스트리가 조회 경로를 열기 전까지 자리만 둔다',
      },
    ],
  },
  data: {
    summary: '데이터 — 소스 건강 행렬 + 완결성. 문제만 먼저, 정상은 접힘',
    stage: 6,
    zones: [
      {
        name: '소스 건강 행렬',
        content: '섹션 건강(상태·as-of·blank_reason) · 신선도 위반',
        data: 'section_health → ui.data_health.v1',
      },
      {
        name: '완결성',
        content: '결정 축 채움률(단계별 scan/score/scenario/entry/manage) · 생산자 없는 축 목록',
        data: 'data_completeness 리포트 · lake D1 · 일봉 적재 로그 · 수집기 · 권한 울타리 → ui.data_health.v1(§20, /api/progress 36초 경로 대체)',
      },
    ],
  },
  requests: {
    summary: '요청·알림 — 조치 요청 · 운영 알림 · 명령 영수증',
    stage: 6,
    zones: [
      {
        name: '조치 요청',
        content: '대표님 조치가 필요한 항목(제목·사유·방법·증거·발생 시각)',
        data: '/api/owner_requests',
        popup: '행 → P-12 조치 요청 모달',
      },
      { name: '운영 알림', content: '운영 알림 목록', data: '/api/alerts' },
      { name: '명령 영수증', content: '명령 영수증(명령 id·접수 시각·상태)', data: 'command_receipts' },
    ],
    notes: ['단계 0: 상단 마스터 경보(또는 "요청" 칩) → 주의 목록 드로어에서 ui.safety.v1 의 경보·조치 요청 원문을 볼 수 있다'],
  },
  logs: {
    summary: '로그 — 프로세스별 로그 꼬리',
    stage: 6,
    zones: [
      { name: '프로세스 선택', content: '로그를 볼 프로세스 선택', data: 'ui.log_tail.v1(§20)' },
      {
        name: '로그 꼬리',
        content: '최근 로그(고정폭, 오류 줄 강조, 검색) · 자동 스크롤 멈춤 토글',
        data: 'ui.log_tail.v1(§20, /api/dev/logs 대체)',
      },
    ],
  },
  gaps: {
    summary: '계약 공백 — 백엔드가 아직 만들지 않아 메인 화면에서 숨긴 칸(개발 목록, 정민님 2026-10-13)',
    stage: 6,
    zones: [{ name: '공백 목록', content: '화면 · 칸 · 값을 낼 작업(이 세션에서 연 화면 기준)', data: '화면이 등록(shell/gaps.svelte.ts) — 서버 조회 없음' }],
  },
};
