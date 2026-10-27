/**
 * 폰 폭(≤ 760px — `mobile.css` · 셸의 폰 경계와 같은 값)을 반응형으로 — 데스크 전체가 쓰는 하나뿐인 폰 판별(화면 상태일 뿐).
 * 폰은 한 항목 한 생각(정민님 2026-10-26 "모바일은 화면이 작으니 모든 정보를 조밀조밀 보여줄 필요가 없을거같다"): 큰 이름 + 회색 한 줄 |
 * 큰 숫자 하나(`widgets/PhoneRow`), 나머지는 눌러서 시트(`shell/Sheet` + `widgets/FactList`). 구조가 바뀌는 자리는
 * `{#if viewport.narrow}` 로 폰 마크업을 고르고, 데스크 폭은 옛 마크업을 그대로 그린다. `isPhone()`(motion.ts)은 이벤트 · 전환 때의 한 번 읽기.
 * `height` · `aspect` = 관계망 배치 비율 · 캔버스 높이.
 *
 * 화면에 붙는 층(아래 탭 바 · 머리 · 서브탭 줄 · 시트 · 막)의 어긋남 보정 — `--vv-top` · `--vv-bottom`(`chromeDrift`).
 */

/** 화면에 붙는 층이 실제로 붙는 자리(고정 위치 측정 막대의 위 · 아래)와 지금 보이는 영역(visualViewport) — 모두 layout viewport 좌표. */
export type ViewportProbe = {
  /** `position: fixed; inset: 0` 측정 막대의 getBoundingClientRect().top · bottom. */
  fixedTop: number;
  fixedBottom: number;
  /** visualViewport.offsetTop · height · scale. */
  vvTop: number;
  vvHeight: number;
  scale: number;
};

/** 보이는 영역이 고정 층보다 이만큼 넘게 짧으면 화상 키보드가 올라온 것(아이폰 키보드 ≈ 260–340px · 주소창 접힘 차이 ≈ 50–100px). */
export const KEYBOARD_MIN_PX = 150;

/**
 * 고정 · 붙는 층을 보이는 영역에 다시 맞출 거리(px) — 위에 붙는 층(`top`)과 아래에 붙는 층(`bottom`) 각각, 아래쪽이 +.
 *
 * iOS 26 Safari 결함(WebKit 297779 · 312149): 주소창이 접히거나 키보드가 닫힌 뒤 layout viewport 가 보이는 영역(visual viewport)에서
 * 떨어진 채 남아, `position: fixed; bottom: 0` 탭 바가 화면 가운데에 뜨고 sticky 머리가 화면 위로 밀려난다(정민님 10-27 14:53 폰 —
 * 머리 · 탭 바가 같은 ≈236px 위로). 애플은 시스템 부품 결함이라 했고 26.1 이후에도 잔여 제보가 있다 — CSS 만으로 피하는 길은 없다.
 * 그래서 측정한 어긋남만큼 층을 옮긴다. 0 인 경우:
 * - 손가락 확대(scale ≠ 1): 고정 층은 원래 layout viewport 에 붙는다(브라우저 정상 동작).
 * - 키보드가 올라온 동안: 탭 바가 키보드 위로 따라 올라오지 않게(보이는 영역이 고정 층보다 KEYBOARD_MIN_PX 넘게 짧음).
 * - 2px 미만: 소수점 흔들림.
 * 페인트만 틀리고 좌표는 맞게 보고하는 변종(312149 첫 보고)은 측정이 0 이라 옮기지 않는다 — 고칠 근거가 없는 자리는 손대지 않는다.
 */
export function chromeDrift(p: ViewportProbe): { top: number; bottom: number } {
  const none = { top: 0, bottom: 0 };
  if (![p.fixedTop, p.fixedBottom, p.vvTop, p.vvHeight, p.scale].every(Number.isFinite)) return none;
  if (Math.abs(p.scale - 1) > 0.01) return none;
  if (p.fixedBottom - p.fixedTop - p.vvHeight > KEYBOARD_MIN_PX) return none;
  const top = Math.round(p.vvTop - p.fixedTop);
  const bottom = Math.round(p.vvTop + p.vvHeight - p.fixedBottom);
  return { top: Math.abs(top) < 2 ? 0 : top, bottom: Math.abs(bottom) < 2 ? 0 : bottom };
}

class Viewport {
  narrow = $state(false);
  height = $state(900);
  /** 지금 적용 중인 보정(px) — 스크롤 위치 계산이 머리 높이에 더한다. */
  drift = $state({ top: 0, bottom: 0 });

  constructor() {
    const mq = globalThis.matchMedia?.('(max-width: 760px)');
    if (!mq) return;
    this.narrow = mq.matches;
    this.height = globalThis.innerHeight || 900;
    mq.addEventListener('change', () => (this.narrow = mq.matches));
    globalThis.addEventListener?.('resize', () => (this.height = globalThis.innerHeight || 900));
    this.watchDrift();
  }

  /** 고정 측정 막대 하나 + visualViewport 변화 · 스크롤마다 한 프레임에 한 번 측정, 값이 바뀔 때만 `--vv-top` · `--vv-bottom` 을 쓴다. */
  private watchDrift() {
    const vv = globalThis.visualViewport;
    const doc = globalThis.document;
    if (!vv || !doc?.body) return;
    const probe = doc.createElement('div');
    probe.setAttribute('aria-hidden', 'true');
    probe.style.cssText = 'position:fixed;inset:0;visibility:hidden;pointer-events:none;z-index:-1;contain:strict';
    doc.body.appendChild(probe);
    const root = doc.documentElement;
    let queued = false;
    const measure = () => {
      queued = false;
      const r = probe.getBoundingClientRect();
      const next = chromeDrift({ fixedTop: r.top, fixedBottom: r.bottom, vvTop: vv.offsetTop, vvHeight: vv.height, scale: vv.scale });
      if (next.top === this.drift.top && next.bottom === this.drift.bottom) return;
      this.drift = next;
      for (const [name, v] of [
        ['--vv-top', next.top],
        ['--vv-bottom', next.bottom],
      ] as const) {
        if (v === 0) root.style.removeProperty(name);
        else root.style.setProperty(name, `${v}px`);
      }
    };
    const queue = () => {
      if (queued) return;
      queued = true;
      requestAnimationFrame(measure);
    };
    vv.addEventListener('resize', queue);
    vv.addEventListener('scroll', queue);
    globalThis.addEventListener('scroll', queue, { passive: true });
    globalThis.addEventListener('pageshow', queue);
    queue();
  }

  /** 그래프 캔버스 폭 ÷ 높이의 대략(블록 줄바꿈 목표). */
  get aspect(): number {
    return this.narrow ? 0.85 : 1.3;
  }
}

export const viewport = new Viewport();
