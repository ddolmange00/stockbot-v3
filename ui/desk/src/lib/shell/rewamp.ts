// 출처: RewampUI (Made by Palak — https://github.com/palakonweb, palakonweb/Rewamp-UI 커밋 45e2460e, MIT CLI·"you own the code") character-scramble-text · velocity-marquee-text · morph-search-capsule 의 계산부를 순수 함수로 다시 씀.
/**
 * plan/UI.md §4.1 부제 해독 · §4.2 T3 테이프 속도 결합 · §4.2 T2/P-14 검색 캡슐 — 화면 부품이 쓰는 계산만 모은다(테스트 대상).
 */

// ─────────────────────────────── 부제 해독(RW-SCRAMBLE) ───────────────────────────────

/** 무작위 글자 집합 — 대문자·숫자만(소문자·기호는 섞지 않는다). */
export const SCRAMBLE_GLYPHS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789';
/** 글자당 확정 간격(시간 기준 — 화면 주사율과 무관). */
export const SCRAMBLE_STEP_MS = 50;

/**
 * 해독 한 장면. 왼쪽부터 `floor(elapsed / step)` 글자가 원문으로 확정되고, 나머지 대문자·숫자 자리는 무작위 글자다.
 * 공백·그 밖의 문자는 처음부터 원문 그대로. 모든 글자가 확정되면 done.
 */
export function scrambleFrame(
  text: string,
  elapsedMs: number,
  random: () => number,
  stepMs: number = SCRAMBLE_STEP_MS,
): { text: string; done: boolean } {
  const fixed = Math.max(0, Math.floor(elapsedMs / stepMs));
  if (fixed >= text.length) return { text, done: true };
  let out = '';
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if (i < fixed || !/[A-Z0-9]/.test(ch)) {
      out += ch;
      continue;
    }
    const pick = Math.min(SCRAMBLE_GLYPHS.length - 1, Math.floor(random() * SCRAMBLE_GLYPHS.length));
    out += SCRAMBLE_GLYPHS[pick];
  }
  return { text: out, done: false };
}

// ─────────────────────────────── 테이프 속도 결합(RW-VELOCITY-MARQUEE) ───────────────────────────────

/** 감아 보기 최대 배율(기본 흐름의 6배, 역방향 포함). */
export const TAPE_MAX_RATE = 6;
/** 복귀 스프링 — 강성 400 · 감쇠 50 · 질량 1 → 감쇠비 1.25(과감쇠, 튐 없음). */
export const TAPE_SPRING = { stiffness: 400, damping: 50 } as const;

export function clampRate(rate: number): number {
  return Math.max(-TAPE_MAX_RATE, Math.min(TAPE_MAX_RATE, rate));
}

/**
 * 드래그 속도(px/s, 오른쪽 +) → 흐름 배율. 기본 흐름은 왼쪽(+1)이므로 왼쪽으로 끌면 앞으로 빨라지고,
 * 오른쪽으로 끌면 거꾸로 흐른다.
 */
export function dragRate(pointerPxPerSec: number, basePxPerSec: number): number {
  return clampRate(-pointerPxPerSec / basePxPerSec);
}

/** 휠 한 번(px 환산 델타, 아래·오른쪽 +)이 더하는 배율. 100px ≈ +1.5배. */
export function wheelImpulse(deltaPx: number): number {
  return deltaPx * 0.015;
}

export interface SpringState {
  x: number;
  v: number;
}

/** 반암시 오일러(질량 1). dt 를 8ms 이하로 쪼개 프레임 간격과 무관하게 같은 곡선을 그린다. */
export function springStep(
  s: SpringState,
  target: number,
  dtSec: number,
  stiffness: number = TAPE_SPRING.stiffness,
  damping: number = TAPE_SPRING.damping,
): SpringState {
  let { x, v } = s;
  let left = Math.max(0, dtSec);
  while (left > 1e-9) {
    const h = Math.min(0.008, left);
    const a = -stiffness * (x - target) - damping * v;
    v += a * h;
    x += v * h;
    left -= h;
  }
  return { x, v };
}

export function springSettled(s: SpringState, target: number, eps = 1e-3): boolean {
  return Math.abs(s.x - target) < eps && Math.abs(s.v) < eps;
}

// ─────────────────────────────── 검색 캡슐 펼침(RW-MORPH-SEARCH) ───────────────────────────────

export interface Box {
  left: number;
  top: number;
  width: number;
  height: number;
}

/** 펼친 패널 안에서 캡슐이 차지하던 영역 — clip-path `inset(위 오른쪽 아래 왼쪽)` px. */
export function capsuleInset(panel: Box, capsule: Box): [number, number, number, number] {
  return [
    Math.max(0, capsule.top - panel.top),
    Math.max(0, panel.left + panel.width - (capsule.left + capsule.width)),
    Math.max(0, panel.top + panel.height - (capsule.top + capsule.height)),
    Math.max(0, capsule.left - panel.left),
  ];
}

/** 캡슐 자리에서 펼친 검색 패널의 자리 — 왼쪽 고정 640px(오른쪽 여백 16px 안), 폰(≤760px)은 전폭(좌우 8px). */
export function searchPanelBox(capsule: Box, viewportWidth: number, phone: boolean): { left: number; top: number; width: number } {
  if (phone) return { left: 8, top: capsule.top, width: Math.max(0, viewportWidth - 16) };
  const left = Math.max(8, Math.min(capsule.left, viewportWidth - 16 - 320));
  return { left, top: capsule.top, width: Math.max(capsule.width, Math.min(640, viewportWidth - left - 16)) };
}
