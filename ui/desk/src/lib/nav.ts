/**
 * 정보구조 — plan/UI.md §3 (페이지 7 · 레일 순서 = 하루 동선; 시장 후보 서브탭 = 셋업 · 관심 · 회사 순위, 2026-10-20 개편).
 * 이 파일은 이름·주소만 담는다. 서브탭별 명세는 각 페이지 청크에 있다(자리표시 페이지 = pages/<page>/spec.ts, 브리핑 = pages/brief/board.ts).
 */

export const PAGE_IDS = ['brief', 'auto', 'discover', 'analysis', 'account', 'system', 'atlas'] as const;
export type PageId = (typeof PAGE_IDS)[number];

export interface TabDef {
  id: string;
  label: string;
}

export interface PageDef {
  id: PageId;
  /** 숫자키 1–7 */
  key: string;
  label: string;
  /** 폰 하단 탭 바에 쓰는 짧은 이름 */
  short: string;
  tabs: readonly TabDef[];
}

export const PAGES: readonly PageDef[] = [
  {
    id: 'brief',
    key: '1',
    label: '브리핑',
    short: '브리핑',
    tabs: [
      { id: 'today', label: '오늘 보드' },
      { id: 'calendar', label: '캘린더·매크로' },
      { id: 'events', label: '이벤트' },
      { id: 'reports', label: '세션 리포트' },
    ],
  },
  {
    id: 'auto',
    key: '2',
    label: '자동매매',
    short: '자동매매',
    tabs: [
      { id: 'kr', label: '국장' },
      { id: 'us', label: '미장' },
      { id: 'portfolio', label: '포트폴리오' },
      { id: 'review', label: '복기·검증' },
      { id: 'paper', label: '모의투자' },
    ],
  },
  {
    id: 'discover',
    key: '3',
    label: '시장 후보',
    short: '후보',
    // 2026-10-20 정민님 승인: 셋업(셋업 → 워치 → 후보 → 보유 한 표) · 관심 · 회사 순위. 옛 후보 · 워치 탭은 셋업의 칩으로
    // (LEGACY_DISCOVER_TAB), 장기 편입 후보(core)는 회사 순위의 팩터 스크린과 같은 값이라 없앴다.
    tabs: [
      { id: 'setups', label: '셋업' },
      { id: 'watch', label: '관심' },
      { id: 'screener', label: '회사 순위' },
    ],
  },
  {
    id: 'analysis',
    key: '4',
    label: '종목분석',
    short: '분석',
    // 2026-10-14 개편(D1·D2 승인): 탭이 아니라 한 문서의 절. 2026-10-19 정민님 변경 1 — 16 → 6 절(pages/analysis/sections/sections.ts).
    // 주소의 마지막 칸은 그 절로 스크롤할 자리다. `overview` = 맨 위(종목 머리), `evidence` = 맨 아래 접힌 근거(목차 밖),
    // `chart` 는 절이 아니라 차트 작업면(전체 화면 — 차트의 크게 단추)을 연다.
    tabs: [
      { id: 'overview', label: '종목 머리' },
      { id: 'summary', label: '요약' },
      { id: 'fundamentals', label: '실적·밸류' },
      { id: 'business', label: '사업' },
      // 펀드(ETF · ETP)에만 있는 절(plan/UI.md §26.3) — 사업 자리에. 그 밖의 종목은 목차에 없고, 이 주소로 오면 옮길 절이 없어 머리에 머문다.
      { id: 'fund', label: 'ETF 구성' },
      { id: 'ownership', label: '수급·주주' },
      { id: 'sector', label: '섹터' },
      { id: 'news', label: '공시·뉴스·일정' },
      { id: 'evidence', label: '근거' },
      { id: 'chart', label: '차트 크게' },
    ],
  },
  {
    id: 'account',
    key: '5',
    label: '계좌',
    short: '계좌',
    tabs: [
      { id: 'holdings', label: '보유·현금' },
      { id: 'fills', label: '체결' },
      { id: 'plan', label: '계획 준수' },
    ],
  },
  {
    id: 'system',
    key: '6',
    label: '시스템',
    short: '시스템',
    tabs: [
      { id: 'status', label: '상태' },
      { id: 'data', label: '데이터' },
      { id: 'requests', label: '요청·알림' },
      { id: 'logs', label: '로그' },
      { id: 'gaps', label: '계약 공백' },
    ],
  },
  {
    id: 'atlas',
    key: '7',
    label: '지도·자료실',
    short: '지도',
    tabs: [
      { id: 'map', label: '시장 지도' },
      { id: 'graph', label: '관계망' },
      { id: 'knowledge', label: '지식' },
      { id: 'library', label: '자료실' },
    ],
  },
];

export function pageDef(id: PageId): PageDef {
  const def = PAGES.find((p) => p.id === id);
  if (!def) throw new Error(`알 수 없는 페이지 ${id}`);
  return def;
}

/** 기본 서브탭이 페이지 주소 자체인 페이지(§3 주소 규칙: /brief, /account). */
const BARE_DEFAULT: Partial<Record<PageId, string>> = { brief: 'today', account: 'holdings' };

/** 서브탭 주소. 종목분석은 종목이 있어야 하므로 analysisPath 를 쓴다. */
export function tabPath(page: PageId, tab: string): string {
  if (BARE_DEFAULT[page] === tab) return `/${page}`;
  return `/${page}/${tab}`;
}

export function analysisPath(market: string, symbol: string, tab = 'overview'): string {
  return `/analysis/${encodeURIComponent(market)}/${encodeURIComponent(symbol)}/${LEGACY_ANALYSIS_TAB[tab] ?? tab}`;
}

/**
 * 옛 종목분석 주소 → 지금 절. 옛 링크·저장된 마지막 주소·북마크가 그 내용을 든 절로 열리게(라우터가 이 표로 한 번에 넘긴다).
 * 2026-10-19 16 절 → 6 절(정민님 변경 1) · 2026-10-14 전 탭(컨센서스는 실적 안, 관계·섹터는 사업 안 — 명세 전수 대응표).
 */
export const LEGACY_ANALYSIS_TAB: Readonly<Record<string, string>> = {
  cover: 'summary',
  earnings: 'fundamentals',
  statements: 'fundamentals',
  valuation: 'fundamentals',
  shareholder: 'ownership',
  dilution: 'ownership',
  market: 'ownership',
  calendar: 'news',
  risks: 'news',
  // 2026-10-19 TERDIEN: 종목분석 = 종목 자체(봇 판단 절 없음 — 자동매매 몫). 옛 봇 판단·시나리오 주소는 요약으로.
  scenarios: 'summary',
  bot: 'summary',
  financials: 'fundamentals',
  flow: 'ownership',
  consensus: 'fundamentals',
  relations: 'business',
};

/**
 * 옛 시장 후보 탭 주소 → 셋업 탭과 그 칩(`?s=`). 옛 링크 · 북마크 · 저장된 마지막 주소가 같은 목록을 연다(2026-10-20 탭 개편).
 */
export const LEGACY_DISCOVER_TAB: Readonly<Record<string, string>> = {
  candidates: 'setups?s=candidate',
  botwatch: 'setups?s=watch',
};

/** 셋업 탭을 그 칩(· 시장)으로 여는 앱 안 주소(`chip` = `?s=` 값 — candidate · watch · held · all). */
export function setupsPath(chip: 'candidate' | 'watch' | 'held' | 'all', market?: 'KR' | 'US'): string {
  return `/discover/setups?s=${chip}${market ? `&m=${market.toLowerCase()}` : ''}`;
}

export function defaultTab(page: PageId): string {
  return pageDef(page).tabs[0].id;
}

export function isBareDefault(page: PageId): boolean {
  return BARE_DEFAULT[page] !== undefined;
}
