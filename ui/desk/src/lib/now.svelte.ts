/**
 * 화면 공용 시계 — 경과 시간("42초 전")·세션 시계가 같은 1초 박자를 쓴다.
 * 숨은 탭에서는 멈추고, 다시 보이면 즉시 맞춘다.
 */
class Now {
  ms = $state(Date.now());
  private timer: ReturnType<typeof setTimeout> | null = null;
  private started = false;

  start(): void {
    if (this.started) return;
    this.started = true;
    const tick = () => {
      this.ms = Date.now();
      this.timer = setTimeout(tick, 1000 - (this.ms % 1000) + 5);
    };
    document.addEventListener('visibilitychange', () => {
      if (document.hidden) {
        if (this.timer !== null) clearTimeout(this.timer);
        this.timer = null;
      } else if (this.timer === null) {
        tick();
      }
    });
    tick();
  }
}

export const now = new Now();
