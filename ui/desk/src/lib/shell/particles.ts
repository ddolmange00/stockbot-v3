/**
 * 스플래시 문구 입자 스프링(plan/UI.md §4.1 · ML-054) — 고정 걸음 적분.
 * 한 걸음 = 1/120초: 60Hz 화면은 프레임당 2걸음, 120Hz 는 1걸음이라 화면 주사율과 무관하게 같은 시간에 수렴한다.
 * 속도(px/걸음)는 그대로 색 구간(속도 → 색)에 쓰인다.
 */
export const PARTICLE_STEP_MS = 1000 / 120;
/** 멈춤(느린 프레임·탭 전환) 뒤 한 프레임에 몰아 돌리는 걸음 상한 — 넘친 시간은 버린다. */
export const PARTICLE_MAX_STEPS = 8;

const K = 0.07;
const DAMP = 0.8;
/** 둘 다 이 아래여야 멈춘 점: 속도(px/걸음) · 제자리까지 거리(|dx|+|dy|, px). */
const REST_SPEED = 0.05;
const REST_DIST = 0.5;

/**
 * 모든 점을 한 걸음 적분하고 아직 움직이는 점의 수를 돌려준다.
 * 멈춤 판정은 속도와 제자리 거리를 함께 본다 — 모든 점이 정지 상태에서 같은 선형 스프링으로 출발하므로
 * 속도만 보면 진동의 반환점(14걸음째)에서 모든 점의 속도가 동시에 0 근처가 되어 제자리에 닿기 전에 멈춘다.
 */
export function stepParticles(
  n: number,
  hx: Float32Array,
  hy: Float32Array,
  px: Float32Array,
  py: Float32Array,
  vx: Float32Array,
  vy: Float32Array,
): number {
  let moving = 0;
  for (let i = 0; i < n; i++) {
    vx[i] = (vx[i] + (hx[i] - px[i]) * K) * DAMP;
    vy[i] = (vy[i] + (hy[i] - py[i]) * K) * DAMP;
    px[i] += vx[i];
    py[i] += vy[i];
    if (Math.abs(vx[i]) + Math.abs(vy[i]) > REST_SPEED || Math.abs(hx[i] - px[i]) + Math.abs(hy[i] - py[i]) > REST_DIST) {
      moving++;
    }
  }
  return moving;
}

/** 지난 프레임 뒤 흐른 시간과 남은 몫(ms)으로 이번 프레임의 걸음 수와 다음 몫을 정한다. */
export function stepsFor(carryMs: number, elapsedMs: number): { steps: number; carry: number } {
  const total = Math.max(0, carryMs + elapsedMs);
  const steps = Math.min(PARTICLE_MAX_STEPS, Math.floor(total / PARTICLE_STEP_MS));
  return { steps, carry: steps < PARTICLE_MAX_STEPS ? total - steps * PARTICLE_STEP_MS : 0 };
}
