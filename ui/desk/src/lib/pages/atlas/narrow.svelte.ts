/** 폰 폭(≤760px) 여부 — 관계망 배치 비율·캔버스 높이·아래 시트가 같이 쓴다(화면 상태일 뿐). */
class Viewport {
  narrow = $state(false);
  height = $state(900);

  constructor() {
    const mq = globalThis.matchMedia?.('(max-width: 760px)');
    if (!mq) return;
    this.narrow = mq.matches;
    this.height = globalThis.innerHeight || 900;
    mq.addEventListener('change', () => (this.narrow = mq.matches));
    globalThis.addEventListener?.('resize', () => (this.height = globalThis.innerHeight || 900));
  }

  /** 그래프 캔버스 폭 ÷ 높이의 대략(블록 줄바꿈 목표). */
  get aspect(): number {
    return this.narrow ? 0.85 : 1.3;
  }
}

export const viewport = new Viewport();
