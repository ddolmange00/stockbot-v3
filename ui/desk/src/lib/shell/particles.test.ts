/**
 * 스플래시 입자 스프링(plan/UI.md §4.1 · ML-054) — 반환점 조기 정지 회귀 · 수렴 시간 · 화면 주사율 무관.
 */
import { describe, expect, it } from 'vitest';
import { PARTICLE_MAX_STEPS, PARTICLE_STEP_MS, stepParticles, stepsFor } from './particles';

/** 제자리 (0,0) 에서 각 거리만큼 떨어져 정지해 있는 점들(스플래시처럼 세로는 0.6배로 눌린 방향). */
function field(distances: number[]) {
  const n = distances.length;
  const f = {
    n,
    hx: new Float32Array(n),
    hy: new Float32Array(n),
    px: new Float32Array(n),
    py: new Float32Array(n),
    vx: new Float32Array(n),
    vy: new Float32Array(n),
  };
  distances.forEach((d, i) => {
    const a = (i + 1) * 1.3;
    f.px[i] = Math.cos(a) * d;
    f.py[i] = Math.sin(a) * d * 0.6;
  });
  return f;
}

type Field = ReturnType<typeof field>;
const step = (f: Field) => stepParticles(f.n, f.hx, f.hy, f.px, f.py, f.vx, f.vy);

describe('입자 스프링 멈춤 판정', () => {
  it('진동 반환점(속도 ≈ 0)에서도 제자리에서 멀면 움직이는 점으로 센다', () => {
    const f = field([300, 700, 1100]);
    let moving = 0;
    for (let s = 0; s < 14; s++) moving = step(f);
    // 14걸음째 = 모든 점의 속도가 동시에 0 근처(속도만 보던 판정은 여기서 멈추고 제자리로 순간이동했다).
    for (let i = 0; i < f.n; i++) expect(Math.abs(f.vx[i]) + Math.abs(f.vy[i])).toBeLessThan(0.05);
    expect(Math.hypot(f.px[0], f.py[0])).toBeGreaterThan(20);
    expect(moving).toBe(3);
  });

  it('멈췄다고 할 때는 모든 점이 제자리 0.5px 안이고, 1,100px 에서 0.45–0.78초에 수렴(§4.1 0–900ms 창)', () => {
    const f = field([300, 700, 1100]);
    let steps = 0;
    let moving = f.n;
    while (moving > 0 && steps < 1000) {
      moving = step(f);
      steps++;
    }
    for (let i = 0; i < f.n; i++) expect(Math.abs(f.px[i]) + Math.abs(f.py[i])).toBeLessThanOrEqual(0.5);
    expect(steps * PARTICLE_STEP_MS).toBeGreaterThan(450);
    expect(steps * PARTICLE_STEP_MS).toBeLessThan(780);
  });
});

describe('고정 걸음(1/120초)', () => {
  it('60Hz 프레임 = 2걸음, 120Hz = 1걸음, 144Hz = 몫을 넘겨 다음 프레임에', () => {
    expect(stepsFor(0, 1000 / 60)).toEqual({ steps: 2, carry: 0 });
    expect(stepsFor(0, 1000 / 120)).toEqual({ steps: 1, carry: 0 });
    const a = stepsFor(0, 1000 / 144);
    expect(a.steps).toBe(0);
    const b = stepsFor(a.carry, 1000 / 144);
    expect(b.steps).toBe(1);
    expect(b.carry).toBeCloseTo((2 * 1000) / 144 - PARTICLE_STEP_MS, 9);
  });

  it('멈춤 뒤에는 상한만 돌고 넘친 시간은 버린다 · 시계가 거꾸로면 0걸음', () => {
    expect(stepsFor(0, 500)).toEqual({ steps: PARTICLE_MAX_STEPS, carry: 0 });
    expect(stepsFor(0, -3)).toEqual({ steps: 0, carry: 0 });
  });

  it('같은 벽시계 시간이면 60Hz 와 120Hz 의 입자 위치가 같다', () => {
    const run = (hz: number) => {
      const f = field([300, 700, 1100]);
      let carry = 0;
      for (let frame = 0; frame < (hz * 3) / 5; frame++) {
        const s = stepsFor(carry, 1000 / hz);
        carry = s.carry;
        for (let k = 0; k < s.steps; k++) step(f);
      }
      return [...f.px, ...f.py];
    };
    expect(run(60)).toEqual(run(120));
  });
});
