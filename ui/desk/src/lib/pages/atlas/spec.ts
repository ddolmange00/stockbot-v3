/** plan/UI.md §5.7 지도·자료실 — "무엇이 무엇과 연결돼 있고, 봇은 무엇을 아는가" */
import type { PageSpec } from '../types';

export const ATLAS: PageSpec = {
  map: {
    summary: '시장 지도 — 현재 /v2 를 이 페이지 안으로',
    stage: 7,
    zones: [
      {
        id: 'M1',
        name: '시장 지도 캔버스',
        width: 9,
        kind: '차트',
        content: '의미 줌(섹터 원 → 시총순 배치) · 색 = 오늘 등락(백엔드 값) · 크기 = 시총 · 커서 렌즈',
        data: '/api/v2/map → ui.market_map.v1(하루 1회 Arrow 스냅샷 + 브라우저 캐시, 등락만 변경분)',
        popup: '휠 확대, 노드 hover = 렌즈(미니 차트), 클릭 → P-01, 범례 = 필터',
      },
      {
        id: 'M2',
        name: '옆 패널',
        width: 3,
        kind: '부가',
        content: '검색 · 섹터 범례(=필터) · 선택 종목 요약 · "관계망에서 보기"',
      },
    ],
    notes: ['대표님 #13: 종목 하나를 누르면 전체 종목이 다 뜨는 문제 → 선택 종목과 연결된 섹터·관계 노드만 강조, 나머지 흐림'],
  },
  graph: {
    summary: '관계망 — 선택 종목 중심 2단계 관계 그래프',
    stage: 7,
    zones: [
      { name: '관계 그래프', content: '선택 종목 중심 2단계 관계 그래프, 관계 유형 토글', data: 'relations → ui.relationship_graph.v1' },
      { name: '옆 목록', content: '관계 유형·근거' },
    ],
    notes: ['노드 클릭 = 중심 이동, 더블클릭 = 종목분석'],
  },
  knowledge: {
    summary: '지식 — 지식 회로 + 학습(사후 판정) 병합',
    stage: 7,
    zones: [
      { name: '지식 회로', content: '종목 논지 · 전략 노트 · 섹터 관점, 최근 항목, 성장', data: '/api/knowledge', popup: '항목 → P-13' },
      { name: '학습(사후 판정)', content: '학습 기록을 지식에 병합', data: 'V108 learn 화면 데이터' },
    ],
  },
  library: {
    summary: '자료실 — 리포트 목록과 받은 편지함',
    stage: 7,
    zones: [
      {
        name: '리포트 목록',
        content: '종목 리포트·전략 자료·미분류',
        data: '/api/reports/library · /api/reports',
        popup: '행 → P-13',
      },
      { name: '받은 편지함', content: '받은 편지함 대기 수' },
      { name: '리서치 라운지', content: '리서치 라운지' },
    ],
    notes: ['[PDF 업로드]는 명령 계약(P-11) 뒤'],
  },
};
