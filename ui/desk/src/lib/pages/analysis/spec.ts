/** plan/UI.md §5.4 종목분석 — "이 종목은 어떤가, 봇은 어떻게 판단했나" */
import type { PageSpec, ZoneSpec } from '../types';

/** 고정 머리(스크롤해도 유지) — 9개 탭 공통. */
const HEADER: ZoneSpec = {
  id: 'H',
  name: '종목 머리',
  width: 12,
  kind: '실시간',
  content:
    '한글 이름 · 코드 · 거래소 · 섹터/테마 칩 · 현재가 · 등락 · 세션 · as-of · 봇 좌표 칩(후보 등급 / 시나리오 상태 / 보유) · ♥ · [시나리오 평가 요청](계약 뒤) · 탭 9개',
};

export const ANALYSIS: PageSpec = {
  overview: {
    summary: '종합 — 탭을 더 누르지 않아도 차트 패턴과 봇의 시나리오가 첫 화면에',
    stage: 3,
    header: HEADER,
    zones: [
      {
        id: 'A1',
        name: '차트 + 패턴',
        width: 8,
        kind: '차트',
        content: '일봉 기본, 패턴·지지/저항·시나리오 레벨(진입 밴드·손절·목표) 겹침, 거래량. 마지막가 점선 + 축 태그 + 맥박 점',
        data: 'ui.instrument_chart.v1 + 변경분 스트림',
        popup: '드래그 이동·휠 확대·더블클릭 복귀, 1D/1W/1M/분봉, 레벨 hover = 해당 시나리오 카드 강조',
      },
      {
        id: 'A2',
        name: '시나리오 A · B · C',
        width: 4,
        kind: '표',
        content: '카드 3장: 진입 조건 · 무효화/손절 · 목표/익절 · 현재가와의 거리 · 필요한 확인 · 유효기간 · 봇 상태. 봇이 산출한 시나리오 그대로, 없으면 "시나리오 산출 없음 — 사유" 한 장',
        data: 'ui.scenario_detail.v1',
        popup: '카드 클릭 → P-02',
      },
      {
        id: 'A3',
        name: '해석 요약',
        width: 6,
        kind: '요약',
        content: '규칙 기반 먼저(지평 점수·슬리브 신호·반대 근거) → 최신 핵심 공시 4단 해석 → AI 보조 해설(표기)',
        data: 'ui.instrument_overview.v1',
        popup: '"근거 보기" = 근거·품질 탭',
      },
      {
        id: 'A4',
        name: '핵심 수치',
        width: 3,
        kind: '실시간',
        content: '시총 · PER · PBR · EPS · 52주 위치 · 거래대금 · 외국인/기관 오늘. 판독줄 형식, 결측은 계약 공백',
        data: 'quick: valuation · market_snapshot · derived_metrics',
      },
      {
        id: 'A5',
        name: '내 포지션',
        width: 3,
        kind: '요약',
        content: '보유 중일 때만 한 줄(수량·평가손익·계획 준수) → 계좌/포지션 드로어',
        data: '/api/position/manual/review · 가상 장부 positions',
        popup: 'P-03',
      },
    ],
  },
  chart: {
    summary: '차트 — 전체 차트 작업면',
    stage: 3,
    header: HEADER,
    zones: [
      {
        name: '차트 작업면',
        content: '멀티 TF, 지표, 공시·실적 핀 + 번호 리더선 주석(ML-052), 실시간 분봉, 비교 겹침',
        data: 'chart/latest · chart/live · technicals · disclosures → ui.instrument_chart.v1',
      },
    ],
    unsupported: [{ market: '국장', reason: '종목 기술지표 공백 (§8 패리티, 09-23 실측)' }],
  },
  scenarios: {
    summary: '시나리오 — 이 종목의 모든 시나리오 이력',
    stage: 3,
    header: HEADER,
    zones: [
      {
        name: '시나리오 이력',
        content: '이 종목의 모든 시나리오 이력(전이 타임라인), 평가 요청 상태, 만료 계보',
        data: 'trading_scenario_views · scenario_transition_events · scenario_evaluation_jobs(이 종목만) → ui.scenario_detail.v1',
      },
    ],
    notes: ['국장·미장 동일 구조'],
  },
  financials: {
    summary: '재무 — 기간 표와 마진 차트, 밸류에이션, 사업 사실',
    stage: 3,
    header: HEADER,
    zones: [
      {
        name: '재무 작업면',
        content: '11개 기간 표 + 매출·영업이익·순이익·마진 차트, 밸류에이션, 피오트로스키 구성, 사업 사실',
        data: 'full: financial_periods · valuation · piotroski · business_facts → ui.instrument_overview.v1',
      },
    ],
    notes: ['국장·미장 모두 있음'],
  },
  news: {
    summary: '공시·뉴스 — 해석 먼저',
    stage: 3,
    header: HEADER,
    zones: [
      {
        name: '공시·뉴스 목록',
        content: '해석 먼저 행(제목 → 한 줄 요약 → 위험도 → 영향), 유형·위험도 필터. 원문은 P-06 안 접힌 칸',
        data: 'full: disclosures · news → ui.instrument_overview.v1',
        popup: '행 → P-06',
      },
    ],
    notes: ['국장·미장 모두 있음'],
  },
  flow: {
    summary: '수급·가격 — 투자자별 흐름과 대차·신용',
    stage: 3,
    header: HEADER,
    zones: [
      {
        name: '수급 작업면',
        content: '투자자별 흐름, 공매도·대차, 신용잔고, 기관 보유',
        data: 'investor_flow · short_interest · short_flow · credit_balance · institutional_ownership',
      },
    ],
    notes: ['09-23 실측: 국장 investor_flow·short_flow·credit_balance 공백 · 미장 short_flow 있음 · 투자자 흐름·신용·기관 보유는 양쪽 공백(§8)'],
  },
  consensus: {
    summary: '컨센서스 — 의견 분포·목표가·실적 일정',
    stage: 3,
    header: HEADER,
    zones: [
      {
        name: '컨센서스 작업면',
        content: '의견 분포·목표가(평균·중앙·최고·최저)·실적 발표 일정·미국 리서치',
        data: 'consensus · upcoming_earnings · us_research',
      },
    ],
    unsupported: [{ market: '국장', reason: '컨센서스·실적 예정 공백 (§8 패리티, 09-23 실측)' }],
  },
  relations: {
    summary: '관계·섹터 — 이 종목 중심 1단계 관계망',
    stage: 3,
    header: HEADER,
    zones: [
      {
        name: '관계망',
        content: '이 종목 중심 1단계 관계망(같은 섹터 청록·지분 겹침 보라·같은 뉴스 주황·같은 ETF 파랑)',
        data: 'ui.relationship_graph.v1 (V108 /api/stock/relations 는 실행 서버 404)',
      },
      {
        name: '섹터 동료 표',
        content: '섹터 동료 표 → 전체는 지도·자료실',
      },
    ],
    notes: ['관계선은 관측 맥락이지 인과·신호가 아니다(V108 계약 유지)'],
  },
  evidence: {
    summary: '근거·품질 — 섹션 건강과 비어 있는 사유',
    stage: 3,
    header: HEADER,
    zones: [
      {
        name: '근거 작업면',
        content: '섹션 건강, 비어 있는 섹션 사유, 빠진 능력, PIT 기준시각, 리비전, 증거 세트 id',
        data: 'section_health · section_blank_reasons · missing_capabilities · pit_cutoff',
      },
    ],
    notes: ['국장·미장 모두 있음'],
  },
};
