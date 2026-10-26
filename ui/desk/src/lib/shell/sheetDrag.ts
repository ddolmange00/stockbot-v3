/**
 * 아래 시트 끌어 닫기 — `Sheet` · 폰 `Drawer` 가 같이 쓴다. 손잡이 · 머리를 잡고 끌면 손가락을 1:1 로 따라오고(위로는 고무줄 저항),
 * 놓을 때 30 % 넘게 내렸거나 아래로 빠르게(0.5px/ms) 튕기면 그 자리 · 그 속도를 `sheetMotion` 의 닫힘 전환(from · velocity)이
 * 이어받는다. 아니면 제자리로 돌아가고, 돌아가는 도중 다시 잡으면 지금 자리에서 이어 끈다(중단 가능).
 * Apple Maps 아래 시트 · 60fps 시트 제스처(같은 상황: 지도 · 차트 위에 목록을 끌어 올리고 내림)에서 빌린 움직임.
 */
import { reducedMotion } from './motion';

function currentOffset(el: HTMLElement): number {
  const m = getComputedStyle(el).transform;
  if (!m || m === 'none') return 0;
  return new DOMMatrixReadOnly(m).m42;
}

export class SheetDrag {
  /** 끌리는 판(`bind:this`). */
  panel: HTMLElement | null = null;
  /** 닫힘 전환이 시작할 자리(px) · 속도(px/ms) — 끌어 닫을 때만 0 이 아니다. */
  releaseAt = 0;
  releaseVelocity = 0;

  #drag: { id: number; startY: number; base: number; lastY: number; lastT: number; v: number } | null = null;
  readonly #close: () => void;

  constructor(close: () => void) {
    this.#close = close;
  }

  /** 다시 열 때는 처음 자리(0)에서. */
  reset(): void {
    this.releaseAt = 0;
    this.releaseVelocity = 0;
  }

  down = (e: PointerEvent): void => {
    const panel = this.panel;
    if (!panel || e.button !== 0) return;
    const base = currentOffset(panel);
    panel.style.transition = 'none';
    panel.style.transform = `translate3d(0,${base}px,0)`;
    this.#drag = { id: e.pointerId, startY: e.clientY, base, lastY: e.clientY, lastT: e.timeStamp, v: 0 };
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  };

  move = (e: PointerEvent): void => {
    const drag = this.#drag;
    const panel = this.panel;
    if (!drag || !panel || e.pointerId !== drag.id) return;
    const raw = drag.base + (e.clientY - drag.startY);
    // 위로 끌면 고무줄(멀수록 덜 따라온다).
    const y = raw >= 0 ? raw : -Math.sqrt(-raw) * 2;
    panel.style.transform = `translate3d(0,${y}px,0)`;
    const dt = e.timeStamp - drag.lastT;
    if (dt > 0) drag.v = 0.8 * ((e.clientY - drag.lastY) / dt) + 0.2 * drag.v;
    drag.lastY = e.clientY;
    drag.lastT = e.timeStamp;
  };

  up = (e: PointerEvent): void => {
    const drag = this.#drag;
    const panel = this.panel;
    if (!drag || !panel || e.pointerId !== drag.id) return;
    const y = Math.max(0, currentOffset(panel));
    const v = drag.v;
    this.#drag = null;
    const h = panel.offsetHeight || 1;
    if (y > h * 0.3 || v > 0.5) {
      this.releaseAt = y;
      this.releaseVelocity = v;
      this.#close();
      return;
    }
    // 제자리로 — CSS 전환(중간에 다시 잡으면 down 이 지금 자리를 읽는다).
    panel.style.transition = reducedMotion() ? 'none' : 'transform var(--dur-sheet) var(--ease-sheet)';
    panel.style.transform = 'translate3d(0,0,0)';
  };
}
