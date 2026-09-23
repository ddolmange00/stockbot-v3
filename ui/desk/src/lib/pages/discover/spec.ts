/** plan/UI.md §5.3 시장 후보 — "지금 살아 있는 기회는 무엇이고 왜인가" */
import type { PageSpec } from '../types';

export const DISCOVER: PageSpec = {
  candidates: {
    summary: '상단 토글 [국장 · 미장](카운트는 백엔드). 포지션·성과 카드는 두지 않는다',
    stage: 4,
    zones: [
      {
        id: 'D1',
        name: '발굴 깔때기',
        width: 12,
        kind: '요약',
        content: '유니버스 → 품질·유동성 → 스카우트 → 후보 · 탈락 사유 상위 3(사유 원문) · 스캔 실행 id·시각',
        data: 'ui.candidate_row.v1.funnel',
        popup: '단계 클릭 = 그 단계 탈락 목록(P-05 형식 재사용)',
      },
      {
        id: 'D2',
        name: '후보 표',
        width: 9,
        kind: '표',
        content: '순위 · 종목(한글명·코드·섹터) · 등급 · 점수 3축 · 스캔 전략 → 유력 진입 전략 · 핵심 레벨 · 현재가·거리 · 봇 상태 · ♥. 가상 스크롤, 2단 라벨은 정합 매트릭스 결과 그대로',
        data: 'ui.candidate_row.v1',
        popup: '행 → P-01 드로어 · 체크 3개 → P-09 비교',
      },
      {
        id: 'D3',
        name: '면 필터',
        width: 3,
        kind: '부가',
        content: '등급 분포 · 플레이북 칩 · 태그 · 후보 유형 · [표 | 레이더](각도 섹터·반지름 점수)',
        data: 'D2와 같은 데이터(클라이언트 필터, Worker)',
        popup: '필터 칩 토글',
      },
      {
        id: 'D4',
        name: '장기 편입 후보(core)',
        width: 12,
        kind: '부가',
        content: 'core 스크린 행, 산출 없으면 사유 한 줄로 접힘',
        data: '/api/core_screen (목표: 동일)',
        popup: '행 → P-01',
      },
    ],
  },
  watch: {
    summary: '관심종목 — 목록 ↔ 상세 나란히',
    stage: 4,
    zones: [
      {
        name: '왼쪽 목록',
        content: '종목 · 분류(가설·등급) · 등록 경로(자동/직접) · 시세·등락 · 관련 뉴스/공시 최신 한 줄 · 봇 좌표',
        data: '현재 watchlist · watchlist_news · watchlist_disclosures · /api/watchlist/classifications',
      },
      {
        name: '오른쪽 상세',
        content: '미니 차트(60일+레벨) · 뉴스·공시 3 · 봇 시나리오 한 줄 · [종목분석 열기]',
        data: '현재 /api/stock/chart/latest',
      },
    ],
    notes: ['분류 변경·삭제는 P-11 계약 뒤'],
  },
  screener: {
    summary: '검색식·태그 — 검색식 영수증',
    stage: 4,
    zones: [
      {
        name: '검색식 영수증',
        content: '검색식마다 오늘 잡은 수·놓친 수·통과 사유 상위, 태그별 적중 한 줄 → 검증 본문은 복기·검증 R2',
        data: '현재 candidates(screener 축) · /api/tag_edge(요약만)',
      },
      {
        name: '미장 팩터 스크린',
        content: '가치·품질·모멘텀 가중, 빠진 축 명시',
        data: '현재 /api/us/screen',
      },
    ],
  },
};
