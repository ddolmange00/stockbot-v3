/**
 * 주소 규칙 — plan/UI.md §3.
 *   /brief(/calendar|/events|/reports) · /auto/kr|us|portfolio|review · /discover/setups(?s=칩)|watch|screener(옛 candidates · botwatch = 셋업 칩)
 *   /analysis/:market/:symbol/:절(13 + 요약 · 차트 크게, 옛 탭 주소는 절로 넘김) · /account(/fills|/plan) · /system/status|data|requests|logs
 *   /atlas/map|graph|knowledge|library · 흐름 지도 진입 /atlas/map/:market(/:섹터 이름) — 시장 KR|US, 이름은 브리핑 섹터(§5.7.2)
 * 종목분석의 시장은 종목 데이터(검색 결과의 analysis_market)가 정한다 — 라우터는 받은 값을 그대로 쓴다.
 * 개발 빌드의 `?fixtures=` 는 앱 안 이동에서 유지되고, `?d=` 는 열린 드로어(§4.5)를 기록한다.
 * 브리핑의 시장 선택은 `?m=kr|us`(없으면 통합) — 네 서브탭이 함께 쓰고, 브리핑으로 가는 앱 안 주소에 붙는다.
 * `//` 로 시작하거나 겹 `/` 가 든 주소는 한 번 정규화한다(그대로 기록하면 다른 출처 주소가 되어 부팅이 멈춘다).
 * 저장해 둔 마지막 주소는 쓰기 전에 검증한다(손상된 값이 영구 빈 화면을 만들지 않게).
 */
import { tick } from 'svelte';
import { reducedMotion } from './shell/motion';
import type { FixtureVariant } from './data/protocol';
import { LEGACY_ANALYSIS_TAB, LEGACY_DISCOVER_TAB, PAGE_IDS, pageDef, isBareDefault, defaultTab, tabPath, type PageId } from './nav';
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
 * 화면 이동을 View Transition 으로(2026-10-07 대표님 "모션"): 바뀌는 내용은 150ms 크로스페이드, 서브탭 밑줄은 새 탭으로 미끄러진다
 * (`view-transition-name: subtab-underline`, PageFrame). 브라우저가 지원하지 않거나 모션 줄이기면 그냥 바꾼다.
 */
function withTransition(update: () => void): void {
  const doc = document as Document & { startViewTransition?: (cb: () => Promise<void>) => unknown };
  if (typeof doc.startViewTransition !== 'function' || reducedMotion()) {
    update();
    return;
  }
  doc.startViewTransition(async () => {
    update();
    await tick();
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
  if (!isPageId(head)) return { route: { kind: 'notfound', path } };
  const page = head;

  if (page === 'analysis') {
    if (seg.length === 1) {
      const lastAnalysis = validStoredPath(memory.lastAnalysis);
      if (lastAnalysis) {
        const resolved = parsePath(lastAnalysis, { lastPath: null, lastAnalysis: null });
        if ('route' in resolved && resolved.route.kind === 'page' && resolved.route.symbol) {
          return { redirect: lastAnalysis };
        }
        // 개편 전 탭 주소로 저장된 마지막 종목 — 옮겨 간 절 주소로 한 번 넘긴다.
        if ('redirect' in resolved && resolved.redirect.startsWith('/analysis/')) return { redirect: resolved.redirect };
      }
      return { route: { kind: 'page', page, tab: 'overview', market: null, symbol: null } };
    }
    if (seg.length === 3) return { redirect: `${path}/overview` };
    if (seg.length !== 4) return { route: { kind: 'notfound', path } };
    const market = decode(seg[1]);
    const symbol = decode(seg[2]);
    const tab = seg[3];
    // 2026-10-14 전 탭 주소(재무·수급·컨센서스·관계·시나리오)는 그 내용이 옮겨 간 절로 넘긴다 — 옛 링크·저장된 마지막 주소가 그대로 열린다.
    const moved = LEGACY_ANALYSIS_TAB[tab];
    if (market && symbol && moved) return { redirect: `/analysis/${seg[1]}/${seg[2]}/${moved}` };
    if (!market || !symbol || !hasTab(page, tab)) return { route: { kind: 'notfound', path } };
    return { route: { kind: 'page', page, tab, market, symbol } };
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
  // 옛 시장 후보 · 후보 / 워치 탭(2026-10-20 개편) — 셋업 탭의 그 칩으로.
  if (page === 'discover' && seg.length === 2 && LEGACY_DISCOVER_TAB[seg[1]]) return { redirect: `/discover/${LEGACY_DISCOVER_TAB[seg[1]]}` };
  // 흐름 지도(§5.7.2): 시장과 (선택) 섹터 이름을 주소에 싣는다 — 새로고침·공유·뒤로 가기에도 같은 자리로 연다.
  if (page === 'atlas' && seg[1] === 'map' && (seg.length === 3 || seg.length === 4)) {
    const market = seg[2].toUpperCase();
    const name = seg.length === 4 ? decode(seg[3]) : null;
    if ((market === 'KR' || market === 'US') && (seg.length === 3 || name)) {
      return { route: { kind: 'page', page, tab: 'map', market, symbol: name } };
    }
    return { route: { kind: 'notfound', path } };
  }
  if (seg.length === 2 && hasTab(page, seg[1])) {
    return { route: { kind: 'page', page, tab: seg[1], market: null, symbol: null } };
  }
  return { route: { kind: 'notfound', path } };
}

class Router {
  route = $state.raw<Route>({ kind: 'notfound', path: '' });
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
      withTransition(() => this.resolve(location.pathname));
    });
  }

  /**
   * 앱 안 주소 — FIXTURE 모드(개발 빌드)의 `?fixtures=`, 브리핑이면 시장 `?m=`, 열린 드로어 `?d=`. `path` 가 제 쿼리를 들고 오면
   * (셋업 칩 `/discover/setups?s=candidate`) 그 쿼리를 앞에 둔다.
   */
  private url(rawPath: string, drawer: string | null = null): string {
    const [path, own] = splitQuery(rawPath);
    const params = new URLSearchParams(own);
    if (this.fixture) params.set('fixtures', this.fixture);
    if (isBriefPath(path)) params.set('m', this.briefMarket.toLowerCase());
    if (drawer) params.set('d', drawer);
    const qs = params.toString();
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
    if (path === current && !own && !replace) return;
    const url = this.href(full);
    if (replace) history.replaceState(null, '', url);
    else history.pushState(null, '', url);
    withTransition(() => this.resolve(path));
  }

  /** 페이지로 이동: 그 페이지에서 마지막으로 본 서브탭, 없으면 기본 서브탭. */
  gotoPage(page: PageId): void {
    this.navigate(this.lastByPage.get(page) ?? (page === 'analysis' ? '/analysis' : tabPath(page, defaultTab(page))));
  }

  /** `?d=` 갱신(히스토리를 늘리지 않는다). */
  setDrawer(value: string | null): void {
    this.drawer = value;
    const params = new URLSearchParams(location.search);
    if (value === null) params.delete('d');
    else params.set('d', value);
    const qs = params.toString();
    history.replaceState(history.state, '', `${location.pathname}${qs ? `?${qs}` : ''}`);
  }

  /** 브리핑 시장 선택 — `?m=` 갱신(히스토리를 늘리지 않는다). */
  setBriefMarket(market: BriefMarket): void {
    this.briefMarketSettled = true;
    writeString('briefMarket', market.toLowerCase());
    if (market === this.briefMarket) return;
    this.briefMarket = market;
    history.replaceState(history.state, '', this.url(location.pathname, this.drawer));
  }

  /** 시장이 아직 정해지지 않았으면(주소에 없음) 세션이 고른 시장으로 한 번 맞춘다. `null` = 세션 미상 — 그대로 둔다. */
  followSession(market: BriefMarket | null): void {
    if (this.briefMarketSettled || market === null) return;
    this.briefMarketSettled = true;
    if (market === this.briefMarket) return;
    this.briefMarket = market;
    if (isBriefPath(location.pathname)) history.replaceState(history.state, '', this.url(location.pathname, this.drawer));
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
      // 시장 후보 안의 이동(옛 탭 → 셋업 칩)은 시장 `?m=` 을 그대로 가져간다.
      const keep = new URLSearchParams(own);
      const m = params.get('m');
      if (m && to.startsWith('/discover/') && !keep.has('m')) keep.set('m', m);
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
    if (route.kind === 'page') {
      const path = location.pathname;
      this.lastByPage.set(route.page, route.page === 'analysis' && !route.symbol ? '/analysis' : path);
      writeString('lastPath', path);
      if (route.page === 'analysis' && route.symbol) writeString('lastAnalysis', path);
    }
  }
}

export const router = new Router();
