/**
 * 폰 폭(≤ 760px — `mobile.css` · 셸의 폰 경계와 같은 값)을 반응형으로 — 데스크 전체가 쓰는 하나뿐인 폰 판별(화면 상태일 뿐).
 * 폰은 한 항목 한 생각(정민님 2026-10-26 "모바일은 화면이 작으니 모든 정보를 조밀조밀 보여줄 필요가 없을거같다"): 큰 이름 + 회색 한 줄 |
 * 큰 숫자 하나(`widgets/PhoneRow`), 나머지는 눌러서 시트(`shell/Sheet` + `widgets/FactList`). 구조가 바뀌는 자리는
 * `{#if viewport.narrow}` 로 폰 마크업을 고르고, 데스크 폭은 옛 마크업을 그대로 그린다. `isPhone()`(motion.ts)은 이벤트 · 전환 때의 한 번 읽기.
 * `height` · `aspect` = 관계망 배치 비율 · 캔버스 높이.
 */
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
