/**
 * 툴팁 — plan/UI.md §4.5: 단위·출처·as-of·짧은 정의. 지연 300ms, 키보드 포커스로도 표시.
 * 화면에 하나만 띄우고(OverlayHost 가 그림), 요소에는 `use:tip={'문구'}` 로 건다.
 */
const DELAY_MS = 300;
export const TOOLTIP_ID = 'desk-tooltip';

class TooltipState {
  text = $state<string | null>(null);
  rect = $state.raw<DOMRect | null>(null);
  owner: HTMLElement | null = null;
}

export const tooltip = new TooltipState();

/**
 * 누르면 곧바로 보이기(지연 없음) — 손가락에는 올림(hover)이 없어 상태 표지(Mark)의 사유를 누름으로 연다(2026-09-27 대표님
 * "사유는 올리거나 누르면"). 같은 요소를 다시 누르면 닫는다. 바깥 누름·스크롤·blur 는 `tip` 이 닫는다.
 */
export function toggleTipNow(node: HTMLElement, text: string | null): void {
  if (!text) return;
  if (tooltip.owner === node && tooltip.text !== null) {
    tooltip.owner = null;
    tooltip.text = null;
    tooltip.rect = null;
    node.removeAttribute('aria-describedby');
    return;
  }
  tooltip.owner = node;
  tooltip.text = text;
  tooltip.rect = node.getBoundingClientRect();
  node.setAttribute('aria-describedby', TOOLTIP_ID);
}

/** 떠 있는 툴팁을 닫는다(주인 요소의 aria 연결도 푼다). */
function closeTip(): void {
  tooltip.owner?.removeAttribute('aria-describedby');
  tooltip.owner = null;
  tooltip.text = null;
  tooltip.rect = null;
}

let outsideBound = false;

/**
 * 손가락으로 연 툴팁은 바깥 누름 · 스크롤에 닫힌다(정민님 10-26 폰 감사: 사유 · 출처 · 근거가 폰에서 안 읽힘 — 툴팁이 누르는 순간
 * 숨었다). 한 번만 건다(캡처 단계 — 다른 칸을 누르면 그 칸의 누름보다 먼저 닫혀 새 툴팁이 뜬다).
 */
function bindOutside(): void {
  if (outsideBound || typeof window === 'undefined') return;
  outsideBound = true;
  window.addEventListener(
    'pointerdown',
    (event) => {
      const owner = tooltip.owner;
      if (owner === null || tooltip.text === null) return;
      if (event.target instanceof Node && owner.contains(event.target)) return;
      closeTip();
    },
    true,
  );
  window.addEventListener(
    'scroll',
    () => {
      if (tooltip.owner !== null) closeTip();
    },
    { capture: true, passive: true },
  );
}

/** 손가락 · 펜 — 올림(hover)이 없어 들어옴 · 나감으로 열고 닫지 않는다. */
function touchLike(event: PointerEvent): boolean {
  return event.pointerType === 'touch' || event.pointerType === 'pen';
}

/** 원래 포커스를 받는 요소(링크·단추·입력·summary·tabindex 지정). */
const NATIVE_FOCUSABLE = 'a[href], button, input, select, textarea, summary, [tabindex]';

export function tip(node: HTMLElement, initial: string | null) {
  let text = initial;
  let timer: ReturnType<typeof setTimeout> | null = null;
  // 사유·출처가 툴팁에만 있는 칸(span·dd·tr 등)도 키보드로 닿게 — 문구가 있는 동안만 탭 순서에 넣는다(§4.5 "키보드 포커스로도 표시").
  const addedTabindex = !node.matches(NATIVE_FOCUSABLE);
  bindOutside();

  function syncFocusable() {
    if (!addedTabindex) return;
    if (text) node.setAttribute('tabindex', '0');
    else node.removeAttribute('tabindex');
  }
  syncFocusable();

  function clear() {
    if (timer !== null) {
      clearTimeout(timer);
      timer = null;
    }
  }

  function show() {
    clear();
    if (!text) return;
    timer = setTimeout(() => {
      timer = null;
      if (!text || !node.isConnected) return;
      tooltip.owner = node;
      tooltip.text = text;
      tooltip.rect = node.getBoundingClientRect();
      node.setAttribute('aria-describedby', TOOLTIP_ID);
    }, DELAY_MS);
  }

  function hide() {
    clear();
    if (tooltip.owner === node) {
      tooltip.owner = null;
      tooltip.text = null;
      tooltip.rect = null;
    }
    node.removeAttribute('aria-describedby');
  }

  function onFocus() {
    if (node.matches(':focus-visible')) show();
  }

  /** 툴팁이 떠 있을 때의 Esc 는 툴팁만 닫는다 — 앱의 Esc(가장 위 오버레이 닫기)까지 가지 않게 여기서 멈춘다. */
  function onKey(event: KeyboardEvent) {
    if (event.key !== 'Escape' || tooltip.owner !== node || tooltip.text === null) return;
    event.stopPropagation();
    event.preventDefault();
    hide();
  }

  // 마우스: 올리면 300ms 뒤 보이고, 나가거나 누르면 숨긴다. 손가락: 단추 · 링크가 아닌 칸(사유 · 출처가 툴팁에만 있는 span · td 등)은
  // 누르면 곧바로 열고 다시 누르면 닫는다 — 단추는 누름이 곧 동작이고, 사유 단추(Mark · Info)는 자기 click 으로 연다.
  function onEnter(event: PointerEvent) {
    if (!touchLike(event)) show();
  }
  function onLeave(event: PointerEvent) {
    if (!touchLike(event)) hide();
  }
  function onDown(event: PointerEvent) {
    if (!touchLike(event)) return hide();
    clear();
    if (addedTabindex && text) toggleTipNow(node, text);
  }

  node.addEventListener('pointerenter', onEnter);
  node.addEventListener('pointerleave', onLeave);
  node.addEventListener('pointerdown', onDown);
  node.addEventListener('focus', onFocus);
  node.addEventListener('blur', hide);
  node.addEventListener('keydown', onKey);

  return {
    update(next: string | null) {
      text = next;
      syncFocusable();
      if (tooltip.owner === node) {
        if (next) tooltip.text = next;
        else hide();
      }
    },
    destroy() {
      hide();
      if (addedTabindex) node.removeAttribute('tabindex');
      node.removeEventListener('pointerenter', onEnter);
      node.removeEventListener('pointerleave', onLeave);
      node.removeEventListener('pointerdown', onDown);
      node.removeEventListener('focus', onFocus);
      node.removeEventListener('blur', hide);
      node.removeEventListener('keydown', onKey);
    },
  };
}
