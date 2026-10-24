/** plan/UI.md §5.6 시스템 — "플랫폼·데이터·런타임을 믿어도 되나" */
import type { PageSpec } from '../types';

export const SYSTEM: PageSpec = {
  status: {
    summary: '상태판 — 프로세스 · 마지막 자료 시각 · 배치 작업 마지막 실행 · 자료 세부(FIX-1025 E14, 옛 데이터 탭을 합침)',
    stage: 6,
    zones: [
      {
        name: '프로세스',
        content: '감독기 · 러너 · 집행기 · 시세 수집기 · 증권사 조회기 · 데스크 서버 — 한 줄에 상태 · 기동 · 마지막 기록 · 재시작 · 실패',
        data: 'ui.runtime_health.v1',
      },
      {
        name: '배치 작업',
        content: '예약 작업마다 마지막 실행의 시작 · 끝 · 결과(작업 래퍼가 쓴 기록)',
        data: '<state>/health/jobs/<task>.json(job_run.v1) → ui.data_health.v1 jobs',
      },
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
};
