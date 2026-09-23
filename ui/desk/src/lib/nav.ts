/**
 * 정보구조 — plan/UI.md §3 (페이지 7 · 서브탭 31, 레일 순서 = 하루 동선).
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
  question: string;
  tabs: readonly TabDef[];
}

export const PAGES: readonly PageDef[] = [
  {
    id: 'brief',
    key: '1',
    label: '브리핑',
    short: '브리핑',
    question: '오늘 시장은 어떤가, 무엇을 봐야 하나',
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
    question: '봇이 지금 무엇을 하고, 돈은 어디에 있나',
    tabs: [
      { id: 'kr', label: '국장' },
      { id: 'us', label: '미장' },
      { id: 'portfolio', label: '포트폴리오' },
      { id: 'review', label: '복기·검증' },
    ],
  },
  {
    id: 'discover',
    key: '3',
    label: '시장 후보',
    short: '후보',
    question: '지금 살아 있는 기회는 무엇이고 왜인가',
    tabs: [
      { id: 'candidates', label: '후보' },
      { id: 'watch', label: '관심종목' },
      { id: 'screener', label: '검색식·태그' },
    ],
  },
  {
    id: 'analysis',
    key: '4',
    label: '종목분석',
    short: '분석',
    question: '이 종목은 어떤가 — 봇의 판단과 근거',
    tabs: [
      { id: 'overview', label: '종합' },
      { id: 'chart', label: '차트' },
      { id: 'scenarios', label: '시나리오' },
      { id: 'financials', label: '재무' },
      { id: 'news', label: '공시·뉴스' },
      { id: 'flow', label: '수급·가격' },
      { id: 'consensus', label: '컨센서스' },
      { id: 'relations', label: '관계·섹터' },
      { id: 'evidence', label: '근거·품질' },
    ],
  },
  {
    id: 'account',
    key: '5',
    label: '계좌',
    short: '계좌',
    question: '브로커에 실제로 무엇이 있나 (가상 장부와 분리)',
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
    question: '플랫폼·데이터·런타임을 믿어도 되나',
    tabs: [
      { id: 'status', label: '상태' },
      { id: 'data', label: '데이터' },
      { id: 'requests', label: '요청·알림' },
      { id: 'logs', label: '로그' },
    ],
  },
  {
    id: 'atlas',
    key: '7',
    label: '지도·자료실',
    short: '지도',
    question: '무엇이 무엇과 연결돼 있고, 봇은 무엇을 아는가',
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
  return `/analysis/${encodeURIComponent(market)}/${encodeURIComponent(symbol)}/${tab}`;
}

export function defaultTab(page: PageId): string {
  return pageDef(page).tabs[0].id;
}

export function isBareDefault(page: PageId): boolean {
  return BARE_DEFAULT[page] !== undefined;
}
