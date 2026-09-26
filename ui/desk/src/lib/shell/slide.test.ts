/**
 * P-11 밀어서 확인 상태 기계(plan/UI.md §6 · §22) — 끝 전에 놓으면 제자리, Enter 1.2초, 진행 중 재입력 무시, 서버 상태만 따른다.
 */
import { describe, expect, it } from 'vitest';
import { END, HOLD_MS, handlePosition, initialSlide, slide, type SlideEvent, type SlideState } from './slide';

function run(events: SlideEvent[], enabled = true, from: SlideState = initialSlide()): { state: SlideState; fired: number } {
  let state = from;
  let fired = 0;
  for (const e of events) {
    const step = slide(state, e, enabled);
    state = step.state;
    if (step.fire) fired += 1;
  }
  return { state, fired };
}

const TRAVEL = 200;
const drag = (to: number): SlideEvent[] => [
  { t: 'pointerDown', x: 10, travel: TRAVEL },
  { t: 'pointerMove', x: 10 + to },
  { t: 'pointerUp' },
];

describe('끌기', () => {
  it('끝 전에 놓으면 제자리로, 보내지 않는다', () => {
    const { state, fired } = run(drag(TRAVEL * 0.9));
    expect(fired).toBe(0);
    expect(state.phase).toBe('idle');
    expect(handlePosition(state)).toBe(0);
  });

  it('끝까지 끌고 놓아야 한 번 보낸다', () => {
    const { state, fired } = run(drag(TRAVEL * END + 1));
    expect(fired).toBe(1);
    expect(state.phase).toBe('sending');
  });

  it('끝까지 끈 채로는 아직 보내지 않는다(놓는 순간 보냄)', () => {
    const { state, fired } = run(drag(TRAVEL).slice(0, 2));
    expect(fired).toBe(0);
    expect(state.phase).toBe('dragging');
    expect(handlePosition(state)).toBe(1);
  });

  it('제자리 길게 누르기(움직임 없음)는 보내지 않는다', () => {
    const { state, fired } = run([{ t: 'pointerDown', x: 10, travel: TRAVEL }, { t: 'tick', at: 5000 }, { t: 'pointerUp' }]);
    expect(fired).toBe(0);
    expect(state.phase).toBe('idle');
  });

  it('끌기 취소(포인터 놓침)는 제자리', () => {
    const { state } = run([{ t: 'pointerDown', x: 0, travel: TRAVEL }, { t: 'pointerMove', x: 150 }, { t: 'pointerCancel' }]);
    expect(state.phase).toBe('idle');
  });
});

describe('Enter 누르기', () => {
  it(`${HOLD_MS}ms 전에 떼면 제자리, 채우면 한 번 보낸다`, () => {
    const early = run([{ t: 'keyDown', at: 1000, repeat: false }, { t: 'tick', at: 1000 + HOLD_MS - 1 }, { t: 'keyUp' }]);
    expect(early.fired).toBe(0);
    expect(early.state.phase).toBe('idle');

    const held = run([
      { t: 'keyDown', at: 1000, repeat: false },
      { t: 'tick', at: 1600 },
      { t: 'keyDown', at: 1700, repeat: true },
      { t: 'tick', at: 1000 + HOLD_MS },
    ]);
    expect(held.fired).toBe(1);
    expect(held.state.phase).toBe('sending');
  });

  it('자동 반복 입력으로 누르기 시작 시각이 다시 잡히지 않는다', () => {
    const { state } = run([{ t: 'keyDown', at: 0, repeat: false }, { t: 'keyDown', at: 900, repeat: true }, { t: 'tick', at: 600 }]);
    expect(state.phase).toBe('holding');
    expect(state.progress).toBeCloseTo(600 / HOLD_MS);
  });

  it('누르는 중 포커스가 떠나면 제자리', () => {
    const { state } = run([{ t: 'keyDown', at: 0, repeat: false }, { t: 'tick', at: 1000 }, { t: 'blur' }, { t: 'tick', at: 1300 }]);
    expect(state.phase).toBe('idle');
  });
});

describe('보낸 뒤', () => {
  const sent = run(drag(TRAVEL)).state;

  it('진행 중 다시 끌기·누르기는 무시한다', () => {
    const { state, fired } = run([...drag(TRAVEL), { t: 'keyDown', at: 0, repeat: false }, { t: 'tick', at: 5000 }], true, sent);
    expect(fired).toBe(0);
    expect(state.phase).toBe('sending');
  });

  it('손잡이는 서버 상태만 따른다: 전송 중 → 접수됨 → 완료', () => {
    let s = sent;
    expect(handlePosition(s)).toBeCloseTo(1 / 3);
    s = slide(s, { t: 'server', phase: 'RECEIVED' }, true).state;
    expect(s.phase).toBe('accepted');
    expect(handlePosition(s)).toBeCloseTo(2 / 3);
    s = slide(s, { t: 'server', phase: 'DISPATCHED' }, true).state;
    expect(s.phase).toBe('accepted');
    s = slide(s, { t: 'server', phase: 'APPLIED' }, true).state;
    expect(s.phase).toBe('done');
    expect(handlePosition(s)).toBe(1);
  });

  it('늦게 온 앞선 상태로 되돌아가지 않고, 끝난 뒤에는 움직이지 않는다', () => {
    let s = slide(sent, { t: 'server', phase: 'RECEIVED' }, true).state;
    s = slide(s, { t: 'server', phase: 'SENDING' }, true).state;
    expect(s.phase).toBe('accepted');
    s = slide(s, { t: 'server', phase: 'REJECTED' }, true).state;
    expect(s.phase).toBe('refused');
    expect(handlePosition(s)).toBe(0);
    const after = run([{ t: 'server', phase: 'APPLIED' }, ...drag(TRAVEL)], true, s);
    expect(after.state.phase).toBe('refused');
    expect(after.fired).toBe(0);
  });

  it('보내기 전의 서버 상태는 무시한다(시간으로 채우는 진행 없음)', () => {
    const { state } = run([{ t: 'server', phase: 'APPLIED' }, { t: 'tick', at: 99_999 }]);
    expect(state.phase).toBe('idle');
    expect(handlePosition(state)).toBe(0);
  });

  it('결과 모름은 완료도 실패도 아니다 — 전송 칸에 멈추고 더 움직이지 않는다', () => {
    let s = slide(sent, { t: 'server', phase: 'UNKNOWN' }, true).state;
    expect(s.phase).toBe('unknown');
    expect(handlePosition(s)).toBeCloseTo(1 / 3);
    s = run([...drag(TRAVEL)], true, s).state;
    expect(s.phase).toBe('unknown');
  });

  it('전달 실패는 제자리 + 실패', () => {
    const s = slide(sent, { t: 'server', phase: 'FAILED' }, true).state;
    expect(s.phase).toBe('failed');
    expect(handlePosition(s)).toBe(0);
  });
});

describe('서버가 허용하지 않을 때', () => {
  it('손 입력은 무시한다', () => {
    const { state, fired } = run([...drag(TRAVEL), { t: 'keyDown', at: 0, repeat: false }, { t: 'tick', at: HOLD_MS * 2 }], false);
    expect(fired).toBe(0);
    expect(state.phase).toBe('idle');
  });

  it('끄는 중에 허용이 꺼지면 제자리', () => {
    const mid = run([{ t: 'pointerDown', x: 0, travel: TRAVEL }, { t: 'pointerMove', x: 199 }]).state;
    const { state, fired } = run([{ t: 'pointerUp' }], false, mid);
    expect(fired).toBe(0);
    expect(state.phase).toBe('idle');
  });
});
