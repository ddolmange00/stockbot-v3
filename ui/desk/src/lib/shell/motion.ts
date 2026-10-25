/**
 * 모션 — 스크립트 쪽 짝(CSS 쪽 = `lib/motion.css`). 수치는 terdiendesign motion 모듈 §2 계약 그대로.
 * - 들어오고 나감 = easeOut(0.23, 1, 0.32, 1) · 화면 위 이동 = easeMove(0.77, 0, 0.175, 1) · 시트 = easeSheet(0.32, 0.72, 0, 1).
 * - 드로어 180ms · 모달 240ms · 팝오버 160ms · 시트 300ms(UI 는 300ms 이하). transform · opacity 만.
 * - 모션 줄이기(OS 설정 또는 data-motion="reduce")면 움직임을 빼고 150ms 투명도만 남긴다.
 * - 선택 표시 이동(탭 · 세그먼트)은 Svelte `Spring` — 중간에 다시 눌러도 지금 자리 · 속도에서 이어진다(SPRING_INDICATOR).
 */
import type { TransitionConfig } from 'svelte/transition';

/** CSS cubic-bezier(x1, y1, x2, y2) 와 같은 곡선(뉴턴법 + 이분법 — WebKit UnitBezier 와 같은 풀이). */
export function cubicBezier(x1: number, y1: number, x2: number, y2: number): (t: number) => number {
  const cx = 3 * x1;
  const bx = 3 * (x2 - x1) - cx;
  const ax = 1 - cx - bx;
  const cy = 3 * y1;
  const by = 3 * (y2 - y1) - cy;
  const ay = 1 - cy - by;
  const sx = (t: number) => ((ax * t + bx) * t + cx) * t;
  const sy = (t: number) => ((ay * t + by) * t + cy) * t;
  const dx = (t: number) => (3 * ax * t + 2 * bx) * t + cx;
  const solve = (x: number) => {
    let t = x;
    for (let i = 0; i < 8; i++) {
      const err = sx(t) - x;
      if (Math.abs(err) < 1e-6) return t;
      const d = dx(t);
      if (Math.abs(d) < 1e-6) break;
      t -= err / d;
    }
    let lo = 0;
    let hi = 1;
    t = x;
    while (lo < hi) {
      const v = sx(t);
      if (Math.abs(v - x) < 1e-6) return t;
      if (x > v) lo = t;
      else hi = t;
      t = (lo + hi) / 2;
      if (hi - lo < 1e-7) break;
    }
    return t;
  };
  return (x: number) => (x <= 0 ? 0 : x >= 1 ? 1 : sy(solve(x)));
}

/** 들어오고 나감 — `--ease-out`. */
export const easeOut = cubicBezier(0.23, 1, 0.32, 1);
/** 화면 위에서 자리 · 모양이 바뀜 — `--ease-move`. */
export const easeMove = cubicBezier(0.77, 0, 0.175, 1);
/** 시트 · 서랍 — `--ease-sheet`. */
export const easeSheet = cubicBezier(0.32, 0.72, 0, 1);

/** 시간(ms) — motion.css 의 같은 이름 변수와 같은 값. */
export const DUR = { press: 140, pop: 160, drop: 200, drawer: 180, modal: 240, move: 240, nav: 220, sheet: 300, reduce: 150 } as const;
/** 팝오버 · 펼침이 시작하는 크기(scale(0) 금지 — 0.95–0.97). */
export const POP_FROM = 0.96;
/**
 * 선택 표시(탭 밑줄 · 세그먼트 면) 스프링 — 살짝 넘쳤다 자리 잡는 "탁" 하는 이동(60fps "Edits Resolution Menu Tab" 의 미끄러지는 면).
 * Svelte Spring 은 프레임 적분이라 stiffness · damping 이 시간과 바로 대응하지 않는다 — 60Hz 에서 약 230ms 안에 1px 안으로 든다.
 */
export const SPRING_INDICATOR = { stiffness: 0.22, damping: 0.78 } as const;

export function reducedMotion(): boolean {
  return (
    document.documentElement.dataset.motion === 'reduce' || window.matchMedia('(prefers-reduced-motion: reduce)').matches
  );
}

export function isPhone(): boolean {
  return window.matchMedia('(max-width: 760px)').matches;
}

/** 드로어: 데스크톱은 오른쪽에서, 폰(아래 시트)은 아래에서. */
export function drawerMotion(_node: Element): TransitionConfig {
  if (reducedMotion()) return { duration: DUR.reduce, css: (t) => `opacity:${t}` };
  const phone = isPhone();
  return {
    duration: DUR.drawer,
    easing: easeOut,
    css: (t, u) => `opacity:${t};transform:${phone ? `translate3d(0,${u * 32}px,0)` : `translate3d(${u * 24}px,0,0)`}`,
  };
}

/** 가운데 모달: 가운데에서 0.96 → 1 로 자라며 나타남(모달만 가운데 원점). 폰(전체 시트)은 아래에서. */
export function modalMotion(_node: Element): TransitionConfig {
  if (reducedMotion()) return { duration: DUR.reduce, css: (t) => `opacity:${t}` };
  const phone = isPhone();
  return {
    duration: DUR.modal,
    easing: easeOut,
    css: (t, u) =>
      `opacity:${t};transform:${phone ? `translate3d(0,${u * 32}px,0)` : `translate3d(0,${u * 8}px,0) scale(${POP_FROM + (1 - POP_FROM) * t})`}`,
  };
}

export function fadeMotion(_node: Element, params: { duration?: number } = {}): TransitionConfig {
  return { duration: reducedMotion() ? DUR.reduce : (params.duration ?? 180), css: (t) => `opacity:${t}` };
}

/**
 * 팝오버 · 메뉴 — 트리거 쪽에서 자란다(`origin` = transform-origin, 예 "left center" · "12px 0"). 0.96 + 투명 → 1, 160ms.
 * 나갈 때는 같은 길로 거꾸로(Svelte 가 같은 함수를 거꾸로 돌린다). 모션 줄이기 = 150ms 투명도만.
 */
export function popoverMotion(node: Element, params: { origin?: string; duration?: number } = {}): TransitionConfig {
  const el = node as HTMLElement;
  if (params.origin) el.style.transformOrigin = params.origin;
  if (reducedMotion()) return { duration: DUR.reduce, css: (t) => `opacity:${t}` };
  return {
    duration: params.duration ?? DUR.pop,
    easing: easeOut,
    css: (t) => `opacity:${t};transform:scale(${POP_FROM + (1 - POP_FROM) * t})`,
  };
}

/**
 * 아래 시트 — 아래에서 올라온다(시트 곡선, 300ms). `from` = 끌던 자리(px, 끌어 닫을 때 그 자리에서 이어 내려간다)와
 * `velocity`(px/ms, 놓을 때 손가락 속도 — 남은 거리를 그 속도로 가면 걸릴 시간으로 줄인다).
 */
export function sheetMotion(node: Element, params: { from?: () => number; velocity?: () => number } = {}): TransitionConfig {
  if (reducedMotion()) return { duration: DUR.reduce, css: (t) => `opacity:${t}` };
  const h = (node as HTMLElement).offsetHeight || window.innerHeight;
  const start = Math.min(h, Math.max(0, params.from?.() ?? 0));
  const v = Math.abs(params.velocity?.() ?? 0);
  const remaining = h - start;
  const byVelocity = v > 0.05 ? remaining / v : Infinity;
  const duration = Math.round(Math.max(120, Math.min(DUR.sheet, byVelocity)));
  return {
    duration,
    easing: easeSheet,
    css: (_t, u) => `transform:translate3d(0,${start + u * remaining}px,0)`,
  };
}
