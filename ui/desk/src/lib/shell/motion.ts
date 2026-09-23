/**
 * 오버레이 전환 — transform·opacity 만 쓴다(§10 움직임: 드로어 180ms · 모달 240ms, 곡선 0.22,1,0.36,1 · 검색 패널은 SearchPanel.svelte).
 * 모션 줄이기(OS 설정 또는 data-motion="reduce")면 150ms 크로스페이드만.
 */
import type { TransitionConfig } from 'svelte/transition';

const EASE = (t: number) => {
  // cubic-bezier(0.22, 1, 0.36, 1) 근사 — easeOutQuint 계열
  return 1 - Math.pow(1 - t, 5);
};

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
  if (reducedMotion()) return { duration: 150, css: (t) => `opacity:${t}` };
  const phone = isPhone();
  return {
    duration: 180,
    easing: EASE,
    css: (t, u) => `opacity:${t};transform:${phone ? `translate3d(0,${u * 32}px,0)` : `translate3d(${u * 24}px,0,0)`}`,
  };
}

/** 가운데 모달: 살짝 떠오르며 나타남. 폰(전체 시트)은 아래에서. */
export function modalMotion(_node: Element): TransitionConfig {
  if (reducedMotion()) return { duration: 150, css: (t) => `opacity:${t}` };
  const phone = isPhone();
  return {
    duration: 240,
    easing: EASE,
    css: (t, u) =>
      `opacity:${t};transform:${phone ? `translate3d(0,${u * 32}px,0)` : `translate3d(0,${u * 12}px,0) scale(${0.98 + 0.02 * t})`}`,
  };
}

export function fadeMotion(_node: Element, params: { duration?: number } = {}): TransitionConfig {
  return { duration: reducedMotion() ? 150 : (params.duration ?? 180), css: (t) => `opacity:${t}` };
}
