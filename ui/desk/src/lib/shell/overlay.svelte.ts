/**
 * 오버레이 관리자 — plan/UI.md §4.5.
 * - 형태: 드로어(오른쪽, 폰은 아래 시트) · 모달(가운데, 뒤 흐림) · 팝오버(앵커 옆 320px).
 * - 모달 위 모달 금지: 새 모달은 기존 모달을 대체한다. 드로어를 열면 모달·팝오버를 닫는다(스택 = 드로어 → 모달 → 팝오버 순).
 * - Esc = 가장 위 오버레이 닫기, 닫히면 연 요소로 포커스 복귀.
 * - 주소 기록: 드로어는 `?d=` 에 키를 남겨 새로고침·공유 시 복원한다.
 */
import type { CommandKind, ScopeKey } from '../data/commands';
import type { BrokerHolding } from '../data/runtime';
import { router, type BriefMarket } from '../router.svelte';

export type OverlayContent =
  | { type: 'palette' }
  | { type: 'symbol'; market: string; code: string }
  | { type: 'caution'; focus: 'all' | 'requests' }
  | { type: 'safety' }
  /** DESK-1018 §3.4 알림 센터 드로어 — 상단 바 종(ui.alert_feed.v1 두 시장). */
  | { type: 'alerts' }
  /** C10 관심 목록 드로어(ui.interest_list.v1) — 종목분석 머리 · 알림 센터 ④ 에서 연다. 연 종목(있으면)을 맨 위에. */
  | { type: 'interest'; market: 'KR' | 'US' | null; symbol: string | null }
  | { type: 'index'; key: string }
  | { type: 'more' }
  /** P-06 이벤트 모달 — 사건(ui.event_radar.v1 항목) 또는 일정(ui.calendar.v1 행)의 id. */
  | { type: 'event'; source: 'events' | 'calendar'; id: string }
  /** P-07 섹터 퀵 모달(§6 — 가운데 720px) — 섹터 id 는 ui.sector_flow.v1 이 준다. 모달이라 주소(`?d=`)에 남기지 않는다. */
  | { type: 'sector'; market: string; sector: string }
  /** 공포·탐욕 상세 팝오버 — 시장판 국장 게이지(KOSPI)를 누른 마우스 옆(ui.market_context.v1 추이 · 구성 7지표). 미장 CNN 게이지는
   * 2026-10-18 에 내렸다(CNN 약관이 자동 이용을 허락하지 않음 — 약관 부록 C5). */
  | { type: 'fearGreed'; market: 'KR' }
  /** 오늘 보드 E 일정 달력의 날짜 팝오버 — 그 날 일정(ui.calendar.v1 행) · [자세히 보기] → 캘린더·매크로(2026-09-27 대표님). */
  | { type: 'calendarDay'; date: string; market: BriefMarket }
  /** 국장 지수 상세 팝오버(lake) — 시장판 VKOSPI 칸(ui.market_context.v1 지금 값 · 전일 대비율 · 일별 추이). */
  | { type: 'lakeIndex'; name: 'vkospi' }
  /** §16 러너 원천 드로어 — P-02 후보·시나리오 · P-03 포지션 · P-04 레인 · P-05 미진입 사유(요청 때 읽음). */
  | { type: 'runtimeCandidate'; id: string }
  | { type: 'runtimePosition'; id: string }
  /**
   * 포지션 창(정민님 10-22 — 시나리오 · 분할매수 · 익절 · 손절 · 무효화 · 차트 + 종목 분석) — 자동매매 보유 표의 한 줄. 모달이라 주소(`?d=`)에
   * 남기지 않는다(기록 전부 = runtimePosition 드로어). `broker` = 그 줄의 증권사 잔고 행(없으면 null + `brokerWhy`).
   */
  | { type: 'holding'; market: 'KR' | 'US'; id: string; symbol: string | null; name: string | null; broker: BrokerHolding | null; brokerWhy: string | null }
  | { type: 'runtimeLane'; market: 'KR' | 'US'; lane: string }
  | { type: 'runtimeNoTrade'; market: 'KR' | 'US'; reason: string | null }
  /** P-09 비교 모달(§6 — 가운데 720px) — 시장 후보의 비교 바구니(최대 3). 모달이라 주소(`?d=`)에 남기지 않는다. */
  | { type: 'compare' }
  /** §19 P-06 종목 공시·뉴스 모달 — 종목분석 공시·뉴스 탭 · 종합 A3 · P-01 의 사건 id(ui.instrument_overview.v1 news). 모달이라 주소에 남기지 않는다. */
  | { type: 'instrumentEvent'; market: 'KR' | 'US'; symbol: string; id: string }
  /** P-13 리포트·지식 드로어(§21) — 지식 항목 id 또는 리포트 기록 해시. 값은 열려 있는 지도·자료실 주제에서 읽는다. */
  | { type: 'atlasItem'; source: 'knowledge' | 'library'; id: string }
  /** §22 P-11 운영 명령 확인 모달 — 플랫폼 명령(종료 절차 · 정지). 계좌 명령은 자동매매 스위치(AutoSwitch). 쓰기라 주소(`?d=`)에 남기지 않는다. */
  | { type: 'command'; kind: CommandKind; scope: ScopeKey };

export type OverlayKind = 'drawer' | 'modal' | 'popover';

export interface OverlayEntry {
  id: number;
  kind: OverlayKind;
  content: OverlayContent;
  /** 닫힐 때 포커스를 돌려줄 요소. */
  returnFocus: HTMLElement | null;
  /** 팝오버 앵커 위치(열 때 한 번 잰다). */
  anchor: DOMRect | null;
  /** `?d=` 에 남길 키(드로어만). */
  urlKey: string | null;
}

const ORDER: Record<OverlayKind, number> = { drawer: 0, modal: 1, popover: 2 };

/** 드로어 주소 키 ↔ 내용. */
export function drawerKey(content: OverlayContent): string | null {
  switch (content.type) {
    case 'symbol':
      return `sym:${content.market}:${content.code}`;
    case 'caution':
      return content.focus === 'requests' ? 'caution:requests' : 'caution';
    case 'safety':
      return 'safety';
    case 'alerts':
      return 'alerts';
    case 'interest':
      return content.market && content.symbol ? `interest:${content.market}:${content.symbol}` : 'interest';
    case 'runtimeCandidate':
      return `rc:${content.id}`;
    case 'runtimePosition':
      return `rp:${content.id}`;
    case 'runtimeLane':
      return `rl:${content.market}:${content.lane}`;
    case 'runtimeNoTrade':
      return `rn:${content.market}:${content.reason ?? 'ALL'}`;
    default:
      return null;
  }
}

/** "시장:나머지" → [시장, 나머지]. 둘 중 하나라도 비면 null. */
function marketAndRest(rest: string): [string, string] | null {
  const cut = rest.indexOf(':');
  if (cut <= 0 || cut === rest.length - 1) return null;
  return [rest.slice(0, cut), rest.slice(cut + 1)];
}

export function contentFromDrawerKey(key: string): OverlayContent | null {
  if (key === 'caution') return { type: 'caution', focus: 'all' };
  if (key === 'caution:requests') return { type: 'caution', focus: 'requests' };
  if (key === 'safety') return { type: 'safety' };
  if (key === 'alerts') return { type: 'alerts' };
  if (key === 'interest') return { type: 'interest', market: null, symbol: null };
  if (key.startsWith('interest:')) {
    const parts = marketAndRest(key.slice(9));
    if (!parts || (parts[0] !== 'KR' && parts[0] !== 'US')) return null;
    const market = parts[0];
    return { type: 'interest', market, symbol: parts[1] };
  }
  if (key.startsWith('sym:')) {
    const parts = marketAndRest(key.slice(4));
    return parts ? { type: 'symbol', market: parts[0], code: parts[1] } : null;
  }
  if (key.startsWith('rc:') && key.length > 3) return { type: 'runtimeCandidate', id: key.slice(3) };
  if (key.startsWith('rp:') && key.length > 3) return { type: 'runtimePosition', id: key.slice(3) };
  if (key.startsWith('rl:') || key.startsWith('rn:')) {
    const parts = marketAndRest(key.slice(3));
    if (!parts || (parts[0] !== 'KR' && parts[0] !== 'US')) return null;
    const market = parts[0];
    if (key.startsWith('rl:')) return { type: 'runtimeLane', market, lane: parts[1] };
    return { type: 'runtimeNoTrade', market, reason: parts[1] === 'ALL' ? null : parts[1] };
  }
  return null;
}

class Overlays {
  stack = $state.raw<OverlayEntry[]>([]);
  private nextId = 1;

  get top(): OverlayEntry | null {
    return this.stack.at(-1) ?? null;
  }

  /** 배경을 inert 로 만들어야 하는가(모달이 열려 있음). */
  get modal(): boolean {
    return this.stack.some((e) => e.kind === 'modal');
  }

  has(type: OverlayContent['type']): boolean {
    return this.stack.some((e) => e.content.type === type);
  }

  /**
   * `point` = 누른 마우스 위치(뷰포트 좌표) — 팝오버를 그 옆에 둔다. 없으면 `anchor` 요소 옆(키보드로 연 경우 등).
   */
  open(
    kind: OverlayKind,
    content: OverlayContent,
    opts: { anchor?: HTMLElement | null; point?: { x: number; y: number } | null; returnFocus?: HTMLElement | null } = {},
  ): void {
    const active = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    let returnFocus = opts.returnFocus !== undefined ? opts.returnFocus : active;
    let next = [...this.stack];
    // 같은 형태는 하나만. 드로어를 열면 그 위(모달·팝오버)도 닫는다. 모달을 열면 팝오버를 닫는다.
    const removed = next.filter((e) => ORDER[e.kind] >= ORDER[kind]);
    next = next.filter((e) => ORDER[e.kind] < ORDER[kind]);
    // 대체되는 오버레이 안에서 연 경우, 원래 트리거로 포커스를 돌려준다.
    for (const e of removed) {
      if (returnFocus && e.returnFocus && isInsideOverlay(returnFocus)) returnFocus = e.returnFocus;
    }
    const urlKey = kind === 'drawer' ? drawerKey(content) : null;
    const entry: OverlayEntry = {
      id: this.nextId++,
      kind,
      content,
      returnFocus,
      anchor: opts.point ? new DOMRect(opts.point.x, opts.point.y, 0, 0) : opts.anchor ? opts.anchor.getBoundingClientRect() : null,
      urlKey,
    };
    this.stack = [...next, entry];
    if (kind === 'drawer') router.setDrawer(urlKey);
  }

  close(id: number, restoreFocus = true): void {
    const entry = this.stack.find((e) => e.id === id);
    if (!entry) return;
    this.stack = this.stack.filter((e) => e.id !== id);
    if (entry.kind === 'drawer' && router.drawer !== null) router.setDrawer(null);
    if (restoreFocus) queueFocus(entry.returnFocus);
  }

  closeTop(): boolean {
    const top = this.top;
    if (!top) return false;
    this.close(top.id);
    return true;
  }

  /** 주소의 `?d=` 가 바뀌어 드로어가 더는 기록되지 않으면(페이지 이동·뒤로 가기) 닫는다. */
  syncWithUrl(urlKey: string | null): void {
    const drawer = this.stack.find((e) => e.kind === 'drawer');
    if (drawer && drawer.urlKey !== urlKey) {
      this.stack = this.stack.filter((e) => e.id !== drawer.id);
    }
  }
}

function isInsideOverlay(el: HTMLElement): boolean {
  return el.closest('[data-overlay]') !== null;
}

function queueFocus(el: HTMLElement | null): void {
  requestAnimationFrame(() => {
    if (el && el.isConnected && !el.closest('[inert]')) {
      el.focus({ preventScroll: true });
      return;
    }
    document.getElementById('page-title')?.focus({ preventScroll: true });
  });
}

export const overlays = new Overlays();

/** 포커스 가둠(Tab 순환) + 첫 포커스. 오버레이 패널에 `use:trapFocus` 로 건다. */
export function trapFocus(node: HTMLElement, initial?: string) {
  // summary(접힌 원문·목록을 여는 자리)도 가둠 순환에 넣는다 — 모달 안 details 가 Tab 순환에서 빠지지 않게.
  const selector =
    'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), details > summary, [tabindex]:not([tabindex="-1"])';
  const focusables = () =>
    Array.from(node.querySelectorAll<HTMLElement>(selector)).filter((el) => el.getClientRects().length > 0);

  requestAnimationFrame(() => {
    const target = (initial ? node.querySelector<HTMLElement>(initial) : null) ?? focusables()[0] ?? node;
    target.focus({ preventScroll: true });
  });

  function onKeydown(event: KeyboardEvent) {
    if (event.key !== 'Tab') return;
    const list = focusables();
    if (list.length === 0) {
      event.preventDefault();
      node.focus();
      return;
    }
    const first = list[0];
    const last = list[list.length - 1];
    if (event.shiftKey && (document.activeElement === first || document.activeElement === node)) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  }

  node.addEventListener('keydown', onKeydown);
  return {
    destroy() {
      node.removeEventListener('keydown', onKeydown);
    },
  };
}
