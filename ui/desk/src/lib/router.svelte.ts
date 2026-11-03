/**
 * 주소 규칙 — plan/UI.md §3(2026-10-21 정보구조 v2).
 *   /brief(/map|/deriv|/macro|/calendar|/events) · 시장 지도 보기 `?view=map|flow` · 흐름 지도 진입 /brief/map/:market(/:섹터 이름)?view=flow
 *   — 시장 KR|US, 이름은 브리핑 섹터(§5.7.2). 옛 흐름·회전 탭 /brief/flow(/…) 는 같은 자리로 넘긴다.
 *   시장 지도 안 관계망 `?focus=<시장>:<종목>`(nav.ts mapFocusPath — 2026-11-03 관계망 탭을 지도 안으로). 옛 /brief/graph · /atlas/graph 는
 *   `/brief/map?focus=`(지도에서 고른 종목)로 넘긴다.
 *   경로가 같고 쿼리만 바뀌는 이동(지도 ↔ 관계망)은 화면 이동 전환 없이 바로 바꾸고, 화면이 쿼리를 `router.search` 로 받는다.
 *   /auto/candidates(?g=묶음&m=시장)|portfolio(?a=paper|toss&t=holdings|fills|plan)|pnl|strategy(?m=시장)
 *   /analysis/:market/:symbol/:칸(차트 chart · 호가·체결 book · 종목정보 절, 옛 칸 주소는 새 칸으로 넘김) · /stock/watch|screener
 *   /system/status|data|requests|logs|gaps · /library
 *   옛 주소(/discover/* · /account/* · /atlas/* · /brief/reports · /auto/kr|us|paper)는 새 자리로 넘긴다(`legacyRedirect`).
 * 종목분석의 시장은 종목 데이터(검색 결과의 analysis_market)가 정한다 — 라우터는 받은 값을 그대로 쓴다.
 * 개발 빌드의 `?fixtures=` 는 앱 안 이동에서 유지되고, `?d=` 는 열린 드로어(§4.5)를 기록한다.
 * 브리핑의 시장 선택은 `?m=kr|us` — 브리핑 서브탭이 함께 쓰고, 브리핑으로 가는 앱 안 주소에 붙는다.
 * `//` 로 시작하거나 겹 `/` 가 든 주소는 한 번 정규화한다(그대로 기록하면 다른 출처 주소가 되어 부팅이 멈춘다).
 * 저장해 둔 마지막 주소는 쓰기 전에 검증한다(손상된 값이 영구 빈 화면을 만들지 않게).
 */
import { tick } from 'svelte';
import { reducedMotion } from './shell/motion';
import type { FixtureVariant } from './data/protocol';
import { ANALYSIS_TABS, analysisTop, KEPT_QUERY, LEGACY_ANALYSIS_TAB, LEGACY_DISCOVER_TAB, PAGE_IDS, pageDef, isAnalysisTab, isBareDefault, defaultTab, portfolioPath, tabPath, type PageId } from './nav';
import { readString, writeString } from './storage';

export type Route =
  | { kind: 'page'; page: PageId; tab: string; market: string | null; symbol: string | null }
  | { kind: 'notfound'; path: string };

export type Resolution = { route: Route } | { redirect: string };

export interface RouteMemory {
  lastPath: string | null;
  lastAnalysis: string | null;
}

/**
 * 브리핑 머리줄의 [국장 · 미장] 선택(§5.1). 통합은 없다(2026-10-12 정민님 14:4x "통합 없애고 국장·미장 각각 전용으로",
 * docs/research/2026-10-12-briefing-split-atlas-memo.md §2).
 */
export type BriefMarket = 'KR' | 'US';
/**
 * 이동 순서 — 페이지 순서 × 100 + 서브탭(종목분석은 위 고정 탭) 순서. 화면 이동의 방향(앞 = 오른쪽에서 · 뒤 = 왼쪽에서)을 정한다.
 */
export function routeRank(route: Route): number | null {
  if (route.kind !== 'page') return null;
  const page = Math.max(0, (PAGE_IDS as readonly string[]).indexOf(route.page));
  const tabs = pageDef(route.page).tabs;
  let tab = tabs.findIndex((t) => t.id === route.tab);
  if (tab < 0 && route.symbol !== null) tab = tabs.length + ANALYSIS_TABS.findIndex((t) => t.id === analysisTop(route.tab));
  return page * 100 + Math.max(0, tab);
}

/**
 * 화면 이동을 View Transition 으로(2026-10-25 정민님 "화면전환 … 세련된 모션"): 머리(상단 바 · 주의 띠) · 레일 · 아래 탭 바는 제자리에
 * 있고, 본문(main)만 이동 방향으로 10px 밀리며 바뀐다(220ms, motion.css "화면 이동"). 같은 자리(쿼리 · 같은 탭)면 바로 바꾼다.
 * 본문의 view-transition-name 은 이동하는 동안만 붙인다(`html.vt-nav`) — 늘 붙여 두면 본문이 쌓임 맥락이 되어 본문 안 팝오버가 머리 밑에 깔린다.
 * 모션 줄이기면 밀림 없이 투명도만(--m-shift = 0). 브라우저가 지원하지 않으면 그냥 바꾼다.
 */
/** 마지막으로 누른 요소(공유 요소 전환 — 목록의 종목 이름 → 종목분석 머리 이름). */
let lastPress: { el: Element; at: number } | null = null;
if (typeof document !== 'undefined') {
  document.addEventListener('pointerdown', (e) => (lastPress = e.target instanceof Element ? { el: e.target, at: performance.now() } : null), { capture: true, passive: true });
}

/**
 * 공유 요소 — 본문 목록에서 방금 누른 짧은 이름(종목 이름 단추 · 링크, 글자 24자 이하)이 종목분석 머리의 이름 자리로 옮겨 간다
 * (60fps Family "카드가 다음 화면 머리로" — 값싼 경우만). 누른 지 0.8초 안 · 본문 안 · 모션 줄이기 아님일 때만, 이동하는 동안만 이름을 붙인다.
 */
function tagShared(): (() => void) | null {
  const p = lastPress;
  if (!p || performance.now() - p.at > 800 || !p.el.isConnected || reducedMotion()) return null;
  const el = p.el.closest('a, button');
  if (!(el instanceof HTMLElement) || !el.closest('#main')) return null;
  const text = el.textContent?.trim() ?? '';
  if (!text || text.length > 24) return null;
  const root = document.documentElement;
  el.style.viewTransitionName = 'sym-name';
  root.dataset.vtSym = '';
  return () => {
    el.style.viewTransitionName = '';
    delete root.dataset.vtSym;
  };
}

function withTransition(update: () => void, rank: () => number | null, shared = false): void {
  const doc = document as Document & { startViewTransition?: (cb: () => Promise<void>) => { finished: Promise<void> } };
  if (typeof doc.startViewTransition !== 'function' || document.hidden) {
    update();
    return;
  }
  const root = document.documentElement;
  const before = rank();
  const untag = shared ? tagShared() : null;
  root.classList.add('vt-nav');
  let vt: { finished: Promise<void> };
  try {
    vt = doc.startViewTransition(async () => {
      update();
      await tick();
      const after = rank();
      root.dataset.navDir = before === null || after === null || after === before ? 'none' : after > before ? 'fwd' : 'back';
    });
  } catch {
    root.classList.remove('vt-nav');
    untag?.();
    update();
    return;
  }
  void vt.finished.finally(() => {
    root.classList.remove('vt-nav');
    delete root.dataset.navDir;
    untag?.();
  });
}

/** `?m=` 값 → 브리핑 시장. 없거나 모르는 값(옛 주소의 `all` 포함)이면 `null` — 세션이 고른다(`Router.followSession`). */
export function parseBriefMarket(value: string | null): BriefMarket | null {
  return value === 'kr' ? 'KR' : value === 'us' ? 'US' : null;
}

/** 마지막으로 고른 브리핑 시장(주소가 시장을 말하지 않고 세션도 모를 때). 없으면 국장. */
function storedBriefMarket(): BriefMarket {
  return parseBriefMarket(readString('briefMarket')) ?? 'KR';
}

function isBriefPath(path: string): boolean {
  return path === '/brief' || path.startsWith('/brief/');
}

function isPageId(value: string): value is PageId {
  return (PAGE_IDS as readonly string[]).includes(value);
}

function hasTab(page: PageId, tab: string): boolean {
  return pageDef(page).tabs.some((t) => t.id === tab);
}

function decode(segment: string): string | null {
  try {
    return decodeURIComponent(segment);
  } catch {
    return null;
  }
}

/** 주소 → 경로와 제 쿼리(`?` 뒤, 없으면 빈 문자열). */
function splitQuery(path: string): [string, string] {
  const i = path.indexOf('?');
  return i < 0 ? [path, ''] : [path.slice(0, i), path.slice(i + 1)];
}

/** 겹 `/` 를 하나로(`//brief` → `/brief`, `/auto//kr` → `/auto/kr`). */
export function normalizePath(path: string): string {
  const collapsed = path.replace(/\/{2,}/g, '/');
  return collapsed.startsWith('/') ? collapsed : `/${collapsed}`;
}

/** 저장해 둔 주소가 이 앱의 경로 모양인지 — 아니면 없는 것으로 본다. */
export function validStoredPath(value: string | null): string | null {
  if (value === null || value.length > 512) return null;
  return /^\/(?!\/)[^\s\\?#]*$/.test(value) ? value : null;
}

/** 옛 관계망 탭 주소가 넘어가는 자리 — 시장 지도 안 관계망, 중심 = 지도에서 마지막으로 고른 종목(nav.ts parseMapFocus 빈 값). */
const LEGACY_GRAPH = '/brief/map?focus=';

/**
 * 옛 페이지(v2 전) 주소 → 새 자리(2026-10-21 정보구조 v2). 시장 후보 · 계좌 · 지도·자료실은 페이지가 없어졌고, 브리핑 · 자동매매의
 * 옛 서브탭 일부는 합쳐졌다. 옛 링크 · 북마크 · 저장된 마지막 주소가 같은 내용을 연다. `null` = 옛 주소가 아님.
 */
function legacyRedirect(seg: readonly string[]): string | null {
  const [head, sub] = seg;
  if (head === 'discover') {
    if (seg.length === 1) return '/auto/candidates';
    if (seg.length !== 2) return null;
    if (sub === 'setups') return '/auto/candidates';
    if (LEGACY_DISCOVER_TAB[sub]) return `/auto/${LEGACY_DISCOVER_TAB[sub]}`;
    if (sub === 'watch' || sub === 'screener') return `/stock/${sub}`;
    return null;
  }
  if (head === 'account') {
    if (seg.length === 1 || (seg.length === 2 && sub === 'holdings')) return portfolioPath('toss');
    if (seg.length === 2 && (sub === 'fills' || sub === 'plan')) return portfolioPath('toss', sub);
    return null;
  }
  if (head === 'atlas') {
    if (seg.length === 1) return '/brief/map';
    if (sub === 'map') {
      // 흐름 지도 진입(시장 · 섹터 이름이 든 주소, §5.7.2)은 시장 지도의 흐름 보기로, 맨 지도는 시장 지도 탭으로.
      if (seg.length === 2) return '/brief/map';
      if (seg.length === 3 || seg.length === 4) return `/brief/map/${seg.slice(2).join('/')}?view=flow`;
      return null;
    }
    if (seg.length !== 2) return null;
    if (sub === 'graph') return LEGACY_GRAPH;
    if (sub === 'knowledge' || sub === 'library') return '/library';
    return null;
  }
  if (head === 'brief' && seg.length === 2 && sub === 'reports') return '/brief';
  // 옛 관계망 탭(2026-11-03 시장 지도 안으로 합침) — 지도에서 마지막으로 고른 종목(없으면 시총 1위)의 관계망.
  if (head === 'brief' && seg.length === 2 && sub === 'graph') return LEGACY_GRAPH;
  // 옛 흐름·회전 탭(2026-10-21 시장 지도의 흐름 보기로 합침) — 시장 · 섹터 이름이 든 진입 주소도 같은 자리로.
  if (head === 'brief' && sub === 'flow') {
    if (seg.length === 2) return '/brief/map?view=flow';
    if (seg.length === 3 || seg.length === 4) return `/brief/map/${seg.slice(2).join('/')}?view=flow`;
    return null;
  }
  if (head === 'auto' && seg.length === 2) {
    if (sub === 'kr' || sub === 'us') return `/auto/candidates?m=${sub}`;
    if (sub === 'paper') return portfolioPath('paper');
    // 측정 전용 복기·검증 탭(FIX-1025 E8 로 지움) — 저장된 옛 주소는 후보로.
    if (sub === 'review') return '/auto/candidates';
    // 셋업 탭 → 후보(DESK-1101 §5-1, 2026-11-01 개명).
    if (sub === 'setups') return '/auto/candidates';
  }
  // 계약 공백 탭(FIX-1025 E8 로 지움) · 데이터 탭(E14 에서 상태판으로 합침) — 저장된 옛 주소는 상태로.
  if (head === 'system' && seg.length === 2 && (sub === 'gaps' || sub === 'data')) return '/system/status';
  if (head === 'stock' && seg.length === 2 && sub === 'analysis') return '/analysis';
  return null;
}

/** 순수 함수: 경로 → 화면 또는 이동할 주소. */
export function parsePath(rawPath: string, memory: RouteMemory): Resolution {
  const normalized = normalizePath(rawPath);
  const path = normalized.length > 1 ? normalized.replace(/\/+$/, '') : normalized;
  if (path === '' || path === '/') {
    const last = validStoredPath(memory.lastPath);
    if (last && last !== '/') {
      const resolved = parsePath(last, { lastPath: null, lastAnalysis: memory.lastAnalysis });
      if (!('route' in resolved) || resolved.route.kind === 'page') return { redirect: last };
    }
    return { redirect: '/brief' };
  }
  const seg = path.split('/').filter(Boolean);
  const head = seg[0];
  const moved = legacyRedirect(seg);
  if (moved) return { redirect: moved };

  // 종목 · 종목분석 — 주소는 `/analysis/:시장/:종목/:칸` 그대로(v2 전과 같은 주소), 칸 = 차트 · 호가·체결 · 종목정보 절.
  if (head === 'analysis') {
    const page: PageId = 'stock';
    if (seg.length === 1) {
      const lastAnalysis = validStoredPath(memory.lastAnalysis);
      if (lastAnalysis) {
        const resolved = parsePath(lastAnalysis, { lastPath: null, lastAnalysis: null });
        if ('route' in resolved && resolved.route.kind === 'page' && resolved.route.symbol) {
          return { redirect: lastAnalysis };
        }
        // 개편 전 탭 주소로 저장된 마지막 종목 — 옮겨 간 칸 주소로 한 번 넘긴다.
        if ('redirect' in resolved && resolved.redirect.startsWith('/analysis/')) return { redirect: resolved.redirect };
      }
      return { route: { kind: 'page', page, tab: 'chart', market: null, symbol: null } };
    }
    if (seg.length === 3) return { redirect: `${path}/chart` };
    if (seg.length !== 4) return { route: { kind: 'notfound', path } };
    const market = decode(seg[1]);
    const symbol = decode(seg[2]);
    const tab = seg[3];
    // 옛 칸 주소(종목 머리 · 재무 · 수급 · 컨센서스 · 관계 · 시나리오)는 그 내용이 옮겨 간 칸으로 넘긴다.
    const legacy = LEGACY_ANALYSIS_TAB[tab];
    if (market && symbol && legacy) return { redirect: `/analysis/${seg[1]}/${seg[2]}/${legacy}` };
    if (!market || !symbol || !isAnalysisTab(tab)) return { route: { kind: 'notfound', path } };
    return { route: { kind: 'page', page, tab, market, symbol } };
  }
  if (!isPageId(head)) return { route: { kind: 'notfound', path } };
  const page = head;
  if (page === 'stock') {
    if (seg.length === 1) return { redirect: '/analysis' };
    if (seg.length === 2 && (seg[1] === 'watch' || seg[1] === 'screener')) return { route: { kind: 'page', page, tab: seg[1], market: null, symbol: null } };
    return { route: { kind: 'notfound', path } };
  }

  // 시장 지도 › 흐름(§5.7.2 흐름 지도 진입): 시장과 (선택) 섹터 이름을 주소에 싣는다 — 새로고침·공유·뒤로 가기에도 같은 자리로 연다.
  if (page === 'brief' && seg[1] === 'map' && (seg.length === 3 || seg.length === 4)) {
    const market = seg[2].toUpperCase();
    const name = seg.length === 4 ? decode(seg[3]) : null;
    if ((market === 'KR' || market === 'US') && (seg.length === 3 || name)) {
      return { route: { kind: 'page', page, tab: 'map', market, symbol: name } };
    }
    return { route: { kind: 'notfound', path } };
  }

  if (isBareDefault(page)) {
    if (seg.length === 1) return { route: { kind: 'page', page, tab: defaultTab(page), market: null, symbol: null } };
    if (seg.length === 2) {
      const tab = seg[1];
      if (tab === defaultTab(page)) return { redirect: `/${page}` };
      if (hasTab(page, tab)) return { route: { kind: 'page', page, tab, market: null, symbol: null } };
    }
    return { route: { kind: 'notfound', path } };
  }

  if (seg.length === 1) return { redirect: tabPath(page, defaultTab(page)) };
  if (seg.length === 2 && hasTab(page, seg[1])) {
    return { route: { kind: 'page', page, tab: seg[1], market: null, symbol: null } };
  }
  return { route: { kind: 'notfound', path } };
}

class Router {
  route = $state.raw<Route>({ kind: 'notfound', path: '' });
  /**
   * 지금 주소의 쿼리(`location.search`). 경로가 같은 이동(지도 ↔ 관계망 `?focus=`)은 화면 이동이 아니라 화면 안 상태라 — 화면이 이 값을 읽어
   * 바꾼다(뒤로 가기 포함).
   */
  search = $state('');
  /** 지금 화면의 경로(뒤로 가기가 경로를 바꾸는지 — 쿼리만 바뀌면 화면 이동 전환을 걸지 않는다). */
  private shownPath = '';
  /** `?d=` 값(열린 드로어). */
  drawer = $state<string | null>(null);
  /** 브리핑 시장(`?m=`) — 다른 페이지에 다녀와도 유지되어 브리핑으로 가는 주소에 붙는다. */
  briefMarket = $state<BriefMarket>('KR');
  /**
   * 시장을 주소나 사용자가 정했는지. 아니면 브리핑이 백엔드 세션(ui.market_session.v1)을 받는 대로 한 번 그 세션의 시장으로
   * 맞춘다(`followSession`) — 그 뒤로는 세션이 바뀌어도 화면을 바꾸지 않는다(보고 있는 탭이 저절로 넘어가지 않게).
   */
  briefMarketSettled = $state(false);
  /** 초기 진입 이후의 이동인지 — 첫 화면에서는 포커스를 옮기지 않는다. */
  navigated = $state(false);
  fixture: FixtureVariant | null = null;
  /** 페이지별 마지막 주소(숫자키 이동이 마지막 서브탭으로 돌아가게). */
  private lastByPage = new Map<PageId, string>();

  init(fixture: FixtureVariant | null): void {
    this.fixture = fixture;
    this.resolve(location.pathname);
    window.addEventListener('popstate', () => {
      this.navigated = true;
      // 쿼리만 바뀐 기록(시장 지도 ↔ 관계망)은 화면 안 전환이 맡는다 — 본문 스냅숏 전환을 걸지 않는다.
      if (normalizePath(location.pathname) === this.shownPath) this.resolve(location.pathname);
      else withTransition(() => this.resolve(location.pathname), () => routeRank(this.route));
    });
  }

  /**
   * 앱 안 주소 — FIXTURE 모드(개발 빌드)의 `?fixtures=`, 브리핑이면 시장 `?m=`, 열린 드로어 `?d=`. `path` 가 제 쿼리를 들고 오면
   * (후보 묶음 `/auto/candidates?g=final`) 그 쿼리를 앞에 둔다.
   */
  private url(rawPath: string, drawer: string | null = null): string {
    const [path, own] = splitQuery(rawPath);
    const params = new URLSearchParams(own);
    if (this.fixture) params.set('fixtures', this.fixture);
    if (isBriefPath(path)) params.set('m', this.briefMarket.toLowerCase());
    if (drawer) params.set('d', drawer);
    // `:` 는 쿼리에 그대로 써도 되는 글자다 — 관계망 주소가 `focus=KR:005930` 로 읽히게(URLSearchParams 는 %3A 로 바꾼다).
    const qs = params.toString().replace(/%3A/gi, ':');
    return qs ? `${path}?${qs}` : path;
  }

  /** 앱 안 링크의 href. */
  href(path: string): string {
    return this.url(path);
  }

  navigate(rawPath: string, replace = false): void {
    const full = normalizePath(rawPath);
    const [path, own] = splitQuery(full);
    const current = location.pathname;
    this.navigated = true;
    // 지금 자리를 다시 누름 = 그대로 — 단 시장 지도 안 관계망(`?focus=`)이 열려 있으면 지도로(관계망은 시장 지도 탭 안의 상태다).
    if (path === current && !own && !replace && !new URLSearchParams(location.search).has('focus')) return;
    const url = this.href(full);
    if (replace) history.replaceState(null, '', url);
    else history.pushState(null, '', url);
    // 같은 경로에서 쿼리만 바뀌면(시장 지도 ↔ 관계망) 화면 안 전환이 맡는다 — 본문 스냅숏 전환을 걸지 않는다.
    if (path === current) {
      this.resolve(path);
      return;
    }
    // 종목분석이 아닌 화면에서 종목분석으로 — 누른 이름이 머리 이름으로 옮겨 간다(공유 요소).
    const shared = path.startsWith('/analysis/') && !(this.route.kind === 'page' && this.route.symbol !== null);
    withTransition(() => this.resolve(path), () => routeRank(this.route), shared);
  }

  /** 페이지로 이동: 그 페이지에서 마지막으로 본 서브탭, 없으면 기본 서브탭. */
  gotoPage(page: PageId): void {
    this.navigate(this.lastByPage.get(page) ?? (page === 'stock' ? '/analysis' : tabPath(page, defaultTab(page))));
  }

  /** `?d=` 갱신(히스토리를 늘리지 않는다). */
  setDrawer(value: string | null): void {
    this.drawer = value;
    const params = new URLSearchParams(location.search);
    if (value === null) params.delete('d');
    else params.set('d', value);
    const qs = params.toString();
    history.replaceState(history.state, '', `${location.pathname}${qs ? `?${qs}` : ''}`);
    this.search = location.search;
  }

  /** 브리핑 시장 선택 — `?m=` 갱신(히스토리를 늘리지 않는다). 화면 쿼리(지도 보기 `?view=` · 관계망 `?focus=`)는 그대로 둔다. */
  setBriefMarket(market: BriefMarket): void {
    this.briefMarketSettled = true;
    writeString('briefMarket', market.toLowerCase());
    if (market === this.briefMarket) return;
    this.briefMarket = market;
    history.replaceState(history.state, '', this.url(`${location.pathname}${location.search}`, this.drawer));
    this.search = location.search;
  }

  /** 시장이 아직 정해지지 않았으면(주소에 없음) 세션이 고른 시장으로 한 번 맞춘다. `null` = 세션 미상 — 그대로 둔다. */
  followSession(market: BriefMarket | null): void {
    if (this.briefMarketSettled || market === null) return;
    this.briefMarketSettled = true;
    if (market === this.briefMarket) return;
    this.briefMarket = market;
    if (isBriefPath(location.pathname)) {
      history.replaceState(history.state, '', this.url(`${location.pathname}${location.search}`, this.drawer));
      this.search = location.search;
    }
  }

  /** 주소의 `?m=` — 시장을 말하면 그대로(정해짐), 아니면 지금 시장을 두고(처음이면 마지막 선택) 세션이 고르게 한다. */
  private takeBriefMarket(m: string | null): void {
    const named = parseBriefMarket(m);
    if (named !== null) {
      this.briefMarket = named;
      this.briefMarketSettled = true;
    } else if (!this.briefMarketSettled) {
      this.briefMarket = storedBriefMarket();
    }
  }

  private resolve(rawPathname: string): void {
    const pathname = normalizePath(rawPathname);
    if (pathname !== rawPathname) {
      // `//brief` 를 그대로 replaceState 하면 다른 출처 주소라 예외가 난다 — 정규화한 주소로 바꿔 둔다.
      history.replaceState(history.state, '', `${pathname}${location.search}`);
    }
    const params = new URLSearchParams(location.search);
    const drawer = params.get('d');
    const memory: RouteMemory = {
      lastPath: validStoredPath(readString('lastPath')),
      lastAnalysis: validStoredPath(readString('lastAnalysis')),
    };
    const resolved = parsePath(pathname, memory);
    if ('redirect' in resolved) {
      if (isBriefPath(resolved.redirect)) this.takeBriefMarket(params.get('m'));
      const [to, own] = splitQuery(resolved.redirect);
      // 자동매매 · 종목 안의 이동(옛 시장 후보 · 계좌 주소 → 후보 · 포트폴리오 계좌)은 원래 주소의 쿼리(`?g=` · `?m=` · `?a=` · `?t=`)를 가져간다.
      const keep = new URLSearchParams(own);
      if (to.startsWith('/auto/') || to.startsWith('/stock/')) for (const k of KEPT_QUERY) if (params.has(k) && !keep.has(k)) keep.set(k, params.get(k)!);
      const qs = keep.toString();
      history.replaceState(null, '', this.url(qs ? `${to}?${qs}` : to, drawer));
      this.resolve(to);
      return;
    }
    const route = resolved.route;
    if (route.kind === 'page' && route.page === 'brief') {
      const m = params.get('m');
      this.takeBriefMarket(m);
      if (m !== null && parseBriefMarket(m) === null) {
        // 모르는 `?m=` 값(옛 `all` 포함)은 주소에서 걷어 낸다(주소 = 화면 상태). 시장은 세션이 고른다.
        params.delete('m');
        const qs = params.toString();
        history.replaceState(history.state, '', `${location.pathname}${qs ? `?${qs}` : ''}`);
      }
    }
    this.route = route;
    this.drawer = drawer;
    this.search = location.search;
    this.shownPath = normalizePath(location.pathname);
    if (route.kind === 'page') {
      const path = location.pathname;
      this.lastByPage.set(route.page, route.page === 'stock' && route.symbol === null && route.tab === 'chart' ? '/analysis' : path);
      writeString('lastPath', path);
      if (route.page === 'stock' && route.symbol) writeString('lastAnalysis', path);
    }
  }
}

export const router = new Router();
