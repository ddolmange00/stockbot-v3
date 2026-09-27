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

/** 원래 포커스를 받는 요소(링크·단추·입력·summary·tabindex 지정). */
const NATIVE_FOCUSABLE = 'a[href], button, input, select, textarea, summary, [tabindex]';

export function tip(node: HTMLElement, initial: string | null) {
  let text = initial;
  let timer: ReturnType<typeof setTimeout> | null = null;
  // 사유·출처가 툴팁에만 있는 칸(span·dd·tr 등)도 키보드로 닿게 — 문구가 있는 동안만 탭 순서에 넣는다(§4.5 "키보드 포커스로도 표시").
  const addedTabindex = !node.matches(NATIVE_FOCUSABLE);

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

  node.addEventListener('pointerenter', show);
  node.addEventListener('pointerleave', hide);
  node.addEventListener('pointerdown', hide);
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
      node.removeEventListener('pointerenter', show);
      node.removeEventListener('pointerleave', hide);
      node.removeEventListener('pointerdown', hide);
      node.removeEventListener('focus', onFocus);
      node.removeEventListener('blur', hide);
      node.removeEventListener('keydown', onKey);
    },
  };
}
