/** plan/UI.md §5.1 브리핑 — "오늘 시장은 어떤가, 무엇을 봐야 하나" */
import type { PageSpec } from '../types';

export const BRIEF: PageSpec = {
  today: {
    question: '한 화면에 오늘 시장의 상태',
    summary: '체온·섹터·수급·일정·핵심 이벤트·봇 한 줄·후보 요약·세션 요약·야간 컨텍스트',
    stage: 1,
    zones: [
      {
        id: 'A',
        name: '시장 체온',
        width: 12,
        kind: '실시간',
        content:
          'KOSPI · KOSDAQ · 야간선물 · 지수 perp · USD/KRW · S&P·NASDAQ·DOW · 美 선물 · VIX 기간구조 · 공포탐욕 — 타일당 값·등락·스파크라인·as-of. 등락은 한국 관례 색(상승 빨강·하락 파랑), 값이 바뀌면 배경 600ms 플래시',
        data: 'ui.index_strip.v1',
        popup: '타일 클릭 → P-08 지수 팝오버',
      },
      {
        id: 'B',
        name: '갭 예보 (장전만 A 옆)',
        content: '예보값·구간·상승 확률. 현재는 모델 미승인 → 사유 원문 표시',
        data: 'open_gap_forecast (status UNAVAILABLE_NO_APPROVED_MODEL) → 동일',
      },
      {
        id: 'C',
        name: '섹터 강도',
        width: 5,
        kind: '차트',
        content: 'RS 순위 막대 25개(국장) / 섹터 ETF 11개(미장), 선도·부진 표시. 시총가중 수익률 vs 시장',
        data: 'ui.sector_flow.v1',
        popup: '막대 클릭 → P-07 섹터 퀵 · "지도에서 보기"',
      },
      {
        id: 'D',
        name: '수급',
        width: 3,
        kind: '실시간',
        content: '외국인·기관 20일 z · 5/20일 누적 (KOSPI·KOSDAQ). 미장은 "미지원" 칩',
        data: 'ui.sector_flow.v1 의 flows 절',
        popup: '행 클릭 = 이벤트 탭 수급 필터',
      },
      {
        id: 'E',
        name: '오늘 일정',
        width: 4,
        kind: '표',
        content: '시각순(국장·미장 섞어 KST), 중요도, 예상/발표, 다음 3건 카운트다운',
        data: 'ui.calendar.v1',
        popup: '행 클릭 → P-06 이벤트',
      },
      {
        id: 'F',
        name: '핵심 이벤트 5',
        width: 7,
        kind: '표',
        content: '무엇 → 핵심 변화 → 의미 → 영향. 종목 칩. 템플릿 문구 금지(원문에서 뽑은 해석만)',
        data: 'ui.event_radar.v1',
        popup: '행 → P-06 · 종목 칩 → P-01 · "전체 이벤트"',
      },
      {
        id: 'G',
        name: '봇 한 줄',
        width: 2,
        kind: '요약',
        content: '모드·러너·진입·보유·대기·오늘 체결',
        data: 'ui.automation.v1 (요약 필드만)',
        popup: '클릭 = 자동매매 국장',
      },
      {
        id: 'H',
        name: '후보 요약',
        width: 3,
        kind: '요약',
        content: '상위 5(순위·이름·등급·유력 진입 전략) + 깔때기 수',
        data: 'ui.candidate_row.v1 (top 5)',
        popup: '행 → P-01 퀵 드로어 · "전체 →"',
      },
      {
        id: 'I',
        name: '세션 요약',
        width: 6,
        kind: '요약',
        content: '시장 논지 3줄 · AI 보조 표기 · 생성 시각. 현재 세션보다 오래되면 STALE 칩',
        data: 'ui.briefing.v1',
        popup: '"원문 보기" → 세션 리포트 탭',
      },
      {
        id: 'J',
        name: '외부·야간 컨텍스트',
        width: 6,
        kind: '부가',
        content: '토큰화 주식·GDR·외부 포지션 — 연구 전용(판단 가중 0), 야간에만 펼침',
        data: '목표 조회 모델 미정 — 현재 kr_night_live(tokenized·gdr) · tokenized_markets · external_position_consensus · external_context_features',
        popup: '야간 외 세션엔 한 줄로 접힘',
      },
    ],
    notes: [
      '페이지 머리줄: [통합 · 국장 · 미장] 선택 · 세션 칩(백엔드 값) · 기준일 briefing_session.session_date 와 기준 · as-of. 선택한 시장은 네 서브탭 모두에 적용',
      '세션에 따라 먼저 보이는 칸·접히는 칸이 바뀐다 — 세션 값은 백엔드가 준다(§5.1 세션표)',
    ],
  },
  calendar: {
    question: '언제 무엇이 발표되고 결과는 어땠나',
    summary: '국장 일정 + 미장 경제지표·실적, 예상·발표·이전·해석',
    stage: 1,
    zones: [
      { name: '주간 띠', content: '7일 띠 — 날짜별 건수·중요도 점' },
      {
        name: '시각순 목록',
        content:
          '행 = KST 시각 · 시장 · 지표/실적 · 중요도 · 예상·발표·이전(수정치) · 해석 한 줄 · 발표 뒤 반응(+5분/+30분, 있을 때만). 미장 경제지표는 survey_consensus·model_nowcast 를 따로 표기',
        data: 'ui.calendar.v1',
        popup: '행 클릭 → P-06',
      },
    ],
    notes: ['필터: 시장·중요도·실적만'],
  },
  events: {
    question: '시장 전체에서 무슨 일이 있었나',
    summary: '공시·뉴스·인물 발언·지분 변동을 한 흐름으로, 해석 4단 먼저',
    stage: 1,
    zones: [
      { name: '필터 줄', content: '유형 칩(공시·뉴스·인물·지분) · 시장 · 중요도 · "관심종목만"' },
      {
        name: '이벤트 피드',
        content: '행 = 시각 · 유형 · 제목 · 4단 해석 · 영향 종목 칩 · 출처. 지분 변동은 오늘 바뀐 행만 기본 표시',
        data: 'ui.event_radar.v1',
        popup: '행 → P-06 · 종목 칩 → P-01',
      },
    ],
  },
  reports: {
    question: '장전·장중·장마감 리포트 원문과 이력',
    summary: 'market_briefs 3종 + 이력, AI 해설(보조 표기)',
    stage: 1,
    zones: [
      { name: '날짜·종류 선택', content: '날짜 선택(available_dates) + 종류 3개 세그먼트' },
      { name: '리포트 원문', content: '본문은 원문 그대로' },
      {
        name: 'AI 해설',
        content: '모델·생성 시각·STALE 여부. 생성 안 된 날은 blank_reason 원문',
        data: 'ui.briefing.v1',
      },
    ],
  },
};
