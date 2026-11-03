/**
 * 정보구조 — plan/UI.md §3. 2026-10-21 정민님 승인 v2: 상위 메뉴 5 = 브리핑 · 자동매매 · 종목 · 시스템 · 자료실(레일 순서 = 숫자키 1–5).
 * 이 파일은 이름·주소만 담는다. 서브탭별 명세는 각 페이지 청크에 있다(자리표시 페이지 = pages/<page>/spec.ts, 브리핑 = pages/brief/board.ts).
 * 옛 페이지(시장 후보 · 계좌 · 지도·자료실)의 주소는 라우터가 새 자리로 넘긴다(router.svelte.ts `legacyRedirect`).
 */

export const PAGE_IDS = ['brief', 'auto', 'stock', 'system', 'library'] as const;
export type PageId = (typeof PAGE_IDS)[number];

export interface TabDef {
  id: string;
  label: string;
}

export interface PageDef {
  id: PageId;
  /** 숫자키 1–5 */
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
    // v2: 오늘 = 옛 오늘 보드 + 세션 리포트(장전 · 장중 · 장마감은 오늘 안의 단계). 시장 지도는 옛 지도·자료실에서,
    // 캘린더 · 매크로는 옛 '캘린더·매크로' 한 탭을 나눴다. 흐름·회전 탭은 2026-10-21 시장 지도의 보기 [지도 · 흐름] 로 합쳤다
    // (정민님 "시장지도에도 흐름이 있는데 흐름·회전 탭이 왜 또 있지" — 옛 주소 /brief/flow 는 /brief/map?view=flow 로 넘긴다).
    // 관계망 탭은 2026-11-03 시장 지도 안으로 합쳤다(정민님 "관계망 탭을 따로 두지 말고 시장지도에서 종목 눌렀을 때 바로 저 화면으로" —
    // 시안 A 이어 붙이기): 주소 = 시장 지도 + `?focus=<시장>:<종목>`(mapFocusPath), 옛 /brief/graph 는 그 자리로 넘긴다.
    tabs: [
      { id: 'today', label: '오늘' },
      { id: 'map', label: '시장 지도' },
      // DESK-1101 §5-1(정민님 2026-11-01): K200 옵션 · 야간선물 · VKOSPI · 풋/콜 = 매크로에서 파생으로(정본).
      { id: 'deriv', label: '파생' },
      { id: 'macro', label: '매크로' },
      { id: 'calendar', label: '캘린더' },
      { id: 'events', label: '이벤트' },
    ],
  },
  {
    id: 'auto',
    key: '2',
    label: '자동매매',
    short: '자동매매',
    // v2: 셋업 = 옛 시장 후보 셋업 + 자동매매 국장 · 미장, 포트폴리오 = 섀도우 · 모의투자 · 실계좌(TOSS, 옛 계좌 페이지) — 안쪽 선택은 `?a=`.
    // DESK-1101 §5-1(정민님 2026-11-01): 셋업 → 후보(AI 최종 선정 — 최종 후보 · 관심 · 제외 · 관찰, 주소 `?g=`). 옛 `/auto/setups` 는 후보로 넘긴다.
    tabs: [
      { id: 'candidates', label: '후보' },
      { id: 'portfolio', label: '포트폴리오' },
      // 정민님 2026-10-27 시안 V2 — 날짜별 · 기간별 손익과 성장 곡선(ui.runtime_pnl.v1).
      { id: 'pnl', label: '수익' },
      // DESK-1101 §5-7(정민님 11-01 시안 B): 배포된 전략 패키지 — 목록 + 규칙 요약(ui.strategies.v1).
      { id: 'strategy', label: '전략' },
    ],
  },
  {
    id: 'stock',
    key: '3',
    label: '종목',
    short: '종목',
    // v2: 종목분석(주소 `/analysis/:시장/:종목/:칸` 그대로) · 관심종목(옛 시장 후보 · 관심) · 꿀종목(회사 등급 S 를 날마다 넘겨 보는 목록 —
    // 옛 종목 발굴의 4그룹 · 회사순위를 하나로, 정민님 10-26 honey.2026-10-26.1 — 주소 id 는 screener 그대로).
    // 종목분석 안의 고정 탭(차트 · 호가·체결 · 종목정보)은 ANALYSIS_TABS, 종목정보 하위 절은 pages/analysis/sections/sections.ts.
    tabs: [
      { id: 'analysis', label: '종목분석' },
      { id: 'watch', label: '관심종목' },
      { id: 'screener', label: '꿀종목' },
    ],
  },
  {
    id: 'system',
    key: '4',
    label: '시스템',
    short: '시스템',
    tabs: [
      { id: 'status', label: '상태' },
      { id: 'requests', label: '요청·알림' },
      { id: 'logs', label: '로그' },
    ],
  },
  {
    id: 'library',
    key: '5',
    label: '자료실',
    short: '자료실',
    // v2: 옛 지식 + 자료실을 한 화면에(차이가 없음 — 정민님). 탭이 하나라 서브탭 줄은 그리지 않는다(PageFrame).
    tabs: [{ id: 'library', label: '자료실' }],
  },
];

export function pageDef(id: PageId): PageDef {
  const def = PAGES.find((p) => p.id === id);
  if (!def) throw new Error(`알 수 없는 페이지 ${id}`);
  return def;
}

/** 기본 서브탭이 페이지 주소 자체인 페이지(§3 주소 규칙: /brief, /library). */
const BARE_DEFAULT: Partial<Record<PageId, string>> = { brief: 'today', library: 'library' };

/** 서브탭 주소. 종목분석은 종목이 있어야 하므로 analysisPath 를 쓴다(`tabPath('stock', 'analysis')` = `/analysis` — 마지막 종목). */
export function tabPath(page: PageId, tab: string): string {
  if (page === 'stock' && tab === 'analysis') return '/analysis';
  if (BARE_DEFAULT[page] === tab) return `/${page}`;
  return `/${page}/${tab}`;
}

/**
 * 종목분석 위 고정 탭(v2): 차트 · 호가·체결 · 종목정보. 주소 `/analysis/:시장/:종목/:칸` 의 칸 = `chart` · `book` · 종목정보 절 id.
 */
export const ANALYSIS_TABS = [
  { id: 'chart', label: '차트' },
  { id: 'book', label: '호가·체결' },
  { id: 'info', label: '종목정보' },
] as const;
export type AnalysisTop = (typeof ANALYSIS_TABS)[number]['id'];

/** 종목정보 하위 절(주소 칸) — pages/analysis/sections/sections.ts 의 절 id 와 같다. */
export const INFO_SECTIONS = ['summary', 'insight', 'fundamentals', 'business', 'fund', 'ownership', 'sector', 'news', 'evidence'] as const;

/** 주소 칸 → 위 고정 탭. */
export function analysisTop(tab: string): AnalysisTop {
  return tab === 'chart' || tab === 'book' ? tab : 'info';
}

/** 종목분석 주소의 마지막 칸으로 받는 값인지(차트 · 호가·체결 · 종목정보 절). */
export function isAnalysisTab(tab: string): boolean {
  return tab === 'chart' || tab === 'book' || (INFO_SECTIONS as readonly string[]).includes(tab);
}

export function analysisPath(market: string, symbol: string, tab = 'chart'): string {
  return `/analysis/${encodeURIComponent(market)}/${encodeURIComponent(symbol)}/${LEGACY_ANALYSIS_TAB[tab] ?? tab}`;
}

/**
 * 옛 종목분석 주소 → 지금 칸. 옛 링크·저장된 마지막 주소·북마크가 그 내용을 든 칸으로 열리게(라우터가 이 표로 한 번에 넘긴다).
 * 2026-10-21 v2: 종목 머리(`overview`) = 기본 탭 차트, `info` = 종목정보 첫 절(요약). 2026-10-19 16 절 → 6 절(정민님 변경 1) ·
 * 2026-10-14 전 탭(컨센서스는 실적 안, 관계·섹터는 사업 안 — 명세 전수 대응표).
 */
export const LEGACY_ANALYSIS_TAB: Readonly<Record<string, string>> = {
  overview: 'chart',
  info: 'summary',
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
 * 옛 시장 후보 탭 주소 → 자동매매 › 후보(옛 셋업 탭 — 2026-10-20 탭 개편, DESK-1101 §5-1 개명). 옛 링크 · 북마크 · 저장된 마지막 주소가
 * 후보 화면을 연다(옛 칩 `?s=` 는 후보 화면의 묶음 탭으로 바뀌어 쓰지 않는다).
 */
export const LEGACY_DISCOVER_TAB: Readonly<Record<string, string>> = {
  candidates: 'candidates',
  botwatch: 'candidates',
};

/** 자동매매 › 후보를 (그 시장으로) 여는 앱 안 주소(옛 자동매매 국장 · 미장 탭 자리). */
export function candidatesPath(market?: 'KR' | 'US'): string {
  return `/auto/candidates${market ? `?m=${market.toLowerCase()}` : ''}`;
}

/**
 * 자동매매 · 포트폴리오 안쪽 계좌(`?a=`): 모의투자(기본) · 실계좌(TOSS — 옛 계좌 페이지, 안쪽 `?t=` 보유·현금 · 체결 · 계획 준수).
 * Shadow 계좌는 퇴역(정민님 2026-10-21).
 */
export const PORTFOLIO_ACCOUNTS = [
  { id: 'paper', label: '모의투자' },
  { id: 'toss', label: '실계좌(TOSS)' },
] as const;
export type PortfolioAccount = (typeof PORTFOLIO_ACCOUNTS)[number]['id'];
export const TOSS_TABS = [
  { id: 'holdings', label: '보유·현금' },
  { id: 'fills', label: '체결' },
  { id: 'plan', label: '계획 준수' },
] as const;

/** 포트폴리오를 그 계좌(· 실계좌 안쪽 탭)로 여는 앱 안 주소. */
export function portfolioPath(account: PortfolioAccount, toss?: string): string {
  if (account === 'paper') return '/auto/portfolio';
  return `/auto/portfolio?a=${account}${account === 'toss' && toss && toss !== 'holdings' ? `&t=${toss}` : ''}`;
}

/**
 * 시장 지도 안 관계망(2026-11-03 정민님 — 관계망 탭을 지도 안으로). 주소 `?focus=<시장>:<종목>` 가 있으면 시장 지도가 그 종목의 관계망을 연다
 * (새로고침 · 공유 링크는 전환 없이 바로). `focus=` 빈 값 = 지도에서 마지막으로 고른 종목(없으면 그 시장 시총 1위) — 옛 관계망 탭 주소
 * (/brief/graph · /atlas/graph)가 넘어오는 자리이고, 지도가 중심을 정하면 주소를 그 종목으로 바꿔 둔다.
 */
export interface MapFocus {
  market: 'KR' | 'US' | null;
  code: string | null;
}

/** `?focus=` 값 → 관계망 중심. 없음 = `null`(지도), 모르는 모양도 `null`(주소를 잘못 써도 지도는 열린다). */
export function parseMapFocus(value: string | null): MapFocus | null {
  if (value === null) return null;
  const v = value.trim();
  if (v === '') return { market: null, code: null };
  const i = v.indexOf(':');
  if (i < 0) return null;
  const market = v.slice(0, i).toUpperCase();
  const code = v.slice(i + 1).trim();
  if ((market !== 'KR' && market !== 'US') || code === '' || code.length > 32 || /\s/.test(code)) return null;
  return { market, code };
}

/** `?focus=` 값(시장 대문자 · 종목 코드 그대로). */
export function mapFocusValue(market: 'KR' | 'US', code: string): string {
  return `${market}:${code}`;
}

/** 그 종목의 관계망을 시장 지도 안에서 여는 앱 안 주소(다른 화면의 [관계망에서 보기]). */
export function mapFocusPath(market: 'KR' | 'US', code: string): string {
  return `/brief/map?focus=${market}:${encodeURIComponent(code)}`;
}

/** 앱 안 링크 · 옛 주소 이동에서 그대로 가져가는 쿼리(후보 묶음 `g` · 시장 `m` · 포트폴리오 계좌 `a` · 실계좌 탭 `t`). */
export const KEPT_QUERY = ['g', 'm', 'a', 't'] as const;

export function defaultTab(page: PageId): string {
  return pageDef(page).tabs[0].id;
}

export function isBareDefault(page: PageId): boolean {
  return BARE_DEFAULT[page] !== undefined;
}
