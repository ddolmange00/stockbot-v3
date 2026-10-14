/**
 * 종목분석 절 목록(2026-10-14 개편, 명세 https://claude.ai/artifact/UpbAF6z6nDkY8Xj8bUehT2 — D1 가 · D2 C 승인).
 * 탭 대신 한 문서: 순서 = 기업 리포트(`ui.company_report.v1`) 절 순서에 봇 판단 · 공시·뉴스 · 근거를 끼운 것.
 * 절마다 어떤 조회 모델 본문을 읽는지(`needs`) — 절이 화면 가까이 오면 그 본문만 받는다(첫 화면은 머리·일봉·러너·계획만).
 * `report` = 그 절에 붙는 리포트 절 id(없으면 리포트 줄 없음).
 */
import type { InstrumentSection } from '../../../data/instrument';

/**
 * 절이 읽는 본문 — 조회 모델 절 7 중 머리(`overview`)를 뺀 여섯 + 리포트 + 펀드 · ETF 보유(N-PORT, `ui.nport_stock_holders.v1` — 주주 ·
 * 수급 두 절이 한 요청을 나눠 씀, plan/UI.md §26.1 · 26.2). 머리·일봉·러너·계획은 늘 받는다.
 */
export type SectionNeed = Exclude<InstrumentSection, 'overview'> | 'report' | 'nport' | 'fund';

export type SectionId =
  | 'cover'
  | 'fund'
  | 'bot'
  | 'earnings'
  | 'statements'
  | 'business'
  | 'valuation'
  | 'shareholder'
  | 'dilution'
  | 'market'
  | 'calendar'
  | 'risks'
  | 'news'
  | 'evidence';

export interface SectionDef {
  id: SectionId;
  label: string;
  needs: readonly SectionNeed[];
  /** 이 절에 붙는 리포트 절 id(`company_report.v1` sections[].id) — 없으면 리포트 줄 없음. */
  report: string | null;
  /** 회사에만 있는 항목의 절 — 펀드(ETF · ETP)면 한 줄로 접고 본문을 받지 않는다(plan/UI.md §26.3). */
  company: boolean;
  /** 펀드(ETF · ETP)에만 있는 절 — 그 밖의 종목에는 목차 · 본문 모두 없다(§26.3 "ETF 구성"). */
  fundOnly?: boolean;
}

export const SECTION_DEFS: readonly SectionDef[] = [
  { id: 'cover', label: '투자 요약', needs: ['report', 'consensus', 'financials'], report: 'cover', company: false },
  { id: 'fund', label: 'ETF 구성', needs: ['fund'], report: null, company: false, fundOnly: true },
  { id: 'bot', label: '봇 판단', needs: [], report: null, company: false },
  { id: 'earnings', label: '실적', needs: ['financials', 'consensus', 'report'], report: 'earnings', company: true },
  { id: 'statements', label: '재무제표', needs: ['financials', 'report'], report: 'statements', company: true },
  { id: 'business', label: '사업', needs: ['financials', 'consensus', 'relations', 'report'], report: 'business', company: true },
  { id: 'valuation', label: '밸류에이션', needs: ['financials', 'report'], report: 'valuation', company: true },
  { id: 'shareholder', label: '주주환원·지배구조', needs: ['flow', 'report', 'nport'], report: 'shareholder', company: false },
  { id: 'dilution', label: '희석·오버행', needs: ['flow', 'report'], report: 'dilution', company: true },
  { id: 'market', label: '수급·시장', needs: ['flow', 'relations', 'report', 'nport'], report: 'market', company: false },
  { id: 'calendar', label: '이벤트 달력', needs: ['consensus', 'report'], report: 'calendar', company: false },
  { id: 'risks', label: '리스크', needs: ['news', 'report'], report: 'risks', company: false },
  { id: 'news', label: '공시·뉴스', needs: ['news'], report: null, company: false },
  { id: 'evidence', label: '근거', needs: ['evidence', 'financials', 'consensus', 'flow'], report: null, company: false },
];

/** 펀드 화면을 여는 종목 종류(심볼 마스터 `InstrumentClass`, plan/UI.md §26.0) — ETN 은 채권형 증권이라 구성이 없어 넣지 않는다. */
export const FUND_CLASSES: readonly string[] = ['ETF', 'ETP'];

/** 이 종목의 절 — 펀드면 펀드 전용 절까지, 아니면 그것을 뺀 목록(문서 순서 그대로). */
export function sectionsFor(fund: boolean): readonly SectionDef[] {
  return fund ? SECTION_DEFS : SECTION_DEFS.filter((d) => !d.fundOnly);
}

/** 머리의 `instrument_class` 가 펀드면 그 코드, 아니거나 미상이면 null(미상은 보통 종목 화면 — 접지 않는다). */
export function fundClassOf(instrumentClass: string | null): string | null {
  return instrumentClass !== null && FUND_CLASSES.includes(instrumentClass) ? instrumentClass : null;
}

const BY_ID = new Map(SECTION_DEFS.map((d) => [d.id, d]));

export function isSectionId(value: string): value is SectionId {
  return BY_ID.has(value as SectionId);
}

export function sectionDef(id: SectionId): SectionDef {
  const def = BY_ID.get(id);
  if (!def) throw new Error(`알 수 없는 절 ${id}`);
  return def;
}

/** 절 요소의 DOM id — 주소의 절로 스크롤하고 목차가 현재 절을 찾는 데 쓴다. */
export function sectionDomId(id: SectionId): string {
  return `sec-${id}`;
}

/**
 * 리포트 배치 표 중 그 절의 라이브 구획(조회 모델 본문 블록)이 이미 그리는 것(D1 가 — 같은 숫자 표는 한 번만). 절 값(G15 '지금 값',
 * SectionValues)은 여기 없는 표만 그리고, 리포트 줄은 문장만(표지는 리포트 표 그대로). 표 id = `rust/stock-analysis/src/report/layout.rs`
 * TABLES(8f). 문장과 근거 칩은 이 표와 관계없이 늘 보인다.
 */
export const LIVE_TABLES: Readonly<Partial<Record<SectionId, readonly string[]>>> = {
  // 연간·분기 손익 = 실적 추이(미니 차트 + 표). 컨센서스 수정 추이 · 서프라이즈 이력은 절 값.
  earnings: ['earnings_annual', 'earnings_quarterly'],
  // 손익·현금흐름 = 최근 네 분기 · TTM 과 실적 표. 재무상태표 · 이익의 질은 절 값.
  statements: ['income_statement', 'cash_flow'],
  // 회사 개요 = 사업 개요 · 사업 사실 원문.
  business: ['profile'],
  // 주요 주주 · 임원 거래 = 지분 공시 블록. 펀드 · ETF 보유(N-PORT) = 펀드 보유 블록(§26.1 — 같은 응답). 배당 · 기관 보유(미장 13F)는 절 값.
  shareholder: ['major_holders', 'insider_trades', 'fund_holders'],
  // 증자·메자닌 발행 = 희석 공시 블록. 오버행 · 미전환 잔액 · 보호예수는 절 값.
  dilution: ['equity_issues'],
  // 기간 성과 · 수급 · 공매도·신용 · 차트 · 레벨 = 첫 화면 차트 · 핵심 수치 · 이 절의 수급 블록. 문장만 붙는다.
  market: ['price_performance', 'flows', 'positioning', 'chart', 'chart_levels'],
};
