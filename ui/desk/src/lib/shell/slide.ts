/**
 * P-11 밀어서 확인 컨트롤의 상태 기계 — plan/UI.md §6 P-11 · §9(RewampUI slide-to-confirm-button: 확인 → 진행 → 결과를 한
 * 컨트롤에, 진행 중 재입력 무시 · 고정 시간 가짜 진행 금지) · §22.
 *
 * - 손잡이를 끝까지 끌고 놓아야 보낸다. 끝 전에 놓으면 제자리로. 제자리 길게 누르기(움직임 없음)는 보내지 않는다.
 * - 키보드 = 포커스 뒤 Enter 를 1.2초 누르고 있기(자동 반복 입력은 무시, 떼면 제자리로).
 * - 보낸 뒤 손잡이는 서버가 알려 준 상태(전송 중 → 접수됨 → 완료·거부)에만 따라 움직인다 — 시간으로 채우는 진행은 없다.
 * - 진행 중·끝난 뒤의 끌기·누르기는 무시한다(한 컨트롤 = 명령 하나).
 * 화면 부품(SlideConfirm.svelte)은 입력을 사건으로 넘기고 여기서 나온 상태만 그린다.
 */

/** Enter 누르기로 보내는 데 필요한 시간. */
export const HOLD_MS = 1200;
/** 끝 판정(이동 가능 길이의 비율). */
export const END = 0.98;

export type SlidePhase = 'idle' | 'dragging' | 'holding' | 'sending' | 'accepted' | 'done' | 'refused' | 'failed' | 'unknown';

/** 서버 영수증의 `phase`(ui.human_command_receipt.v1). UNKNOWN = 결과 모름(보내지 않았다는 뜻 아님). */
export type ServerPhase = 'SENDING' | 'RECEIVED' | 'DISPATCHED' | 'APPLIED' | 'REJECTED' | 'FAILED' | 'UNKNOWN';

export interface SlideState {
  phase: SlidePhase;
  /** 손 입력의 진행(0–1) — 끌기·누르기 중에만 의미가 있다. */
  progress: number;
  /** 끌기 시작 x(px). */
  originX: number;
  /** 손잡이가 움직일 수 있는 길이(px). */
  travel: number;
  /** Enter 누르기 시작 시각(ms). */
  holdStart: number | null;
}

export type SlideEvent =
  | { t: 'pointerDown'; x: number; travel: number }
  | { t: 'pointerMove'; x: number }
  | { t: 'pointerUp' }
  | { t: 'pointerCancel' }
  | { t: 'keyDown'; at: number; repeat: boolean }
  | { t: 'keyUp' }
  | { t: 'tick'; at: number }
  | { t: 'blur' }
  | { t: 'server'; phase: ServerPhase };

export interface SlideStep {
  state: SlideState;
  /** 이 사건으로 명령을 보내야 하는가(한 번만 참이 된다). */
  fire: boolean;
}

export function initialSlide(): SlideState {
  return { phase: 'idle', progress: 0, originX: 0, travel: 0, holdStart: null };
}

const IN_FLIGHT: readonly SlidePhase[] = ['sending', 'accepted'];
const TERMINAL: readonly SlidePhase[] = ['done', 'refused', 'failed', 'unknown'];

/** 서버 상태 → 컨트롤 상태와 그 순위(뒤로 가지 않는다 — 늦게 도착한 조회가 진행을 되돌리지 않게). */
function fromServer(phase: ServerPhase): { phase: SlidePhase; rank: number } {
  switch (phase) {
    case 'SENDING':
      return { phase: 'sending', rank: 1 };
    case 'RECEIVED':
    case 'DISPATCHED':
      return { phase: 'accepted', rank: 2 };
    case 'APPLIED':
      return { phase: 'done', rank: 3 };
    case 'REJECTED':
      return { phase: 'refused', rank: 3 };
    case 'FAILED':
      return { phase: 'failed', rank: 3 };
    case 'UNKNOWN':
      return { phase: 'unknown', rank: 3 };
  }
}

function rankOf(phase: SlidePhase): number {
  if (phase === 'sending') return 1;
  if (phase === 'accepted') return 2;
  return TERMINAL.includes(phase) ? 3 : 0;
}

const clamp01 = (v: number) => (Number.isFinite(v) ? Math.min(1, Math.max(0, v)) : 0);

const IDLE = (s: SlideState): SlideState => ({ ...s, phase: 'idle', progress: 0, holdStart: null });
const SENDING = (s: SlideState): SlideState => ({ ...s, phase: 'sending', progress: 1, holdStart: null });

/**
 * 사건 하나를 적용한다. `enabled` = 서버가 이 명령을 지금 허용하는가 — 거짓이면 손 입력은 무시한다(서버 상태는 계속 따른다).
 */
export function slide(state: SlideState, event: SlideEvent, enabled: boolean): SlideStep {
  const same = { state, fire: false };
  if (event.t === 'server') {
    // 서버 상태는 보낸 뒤에만 의미가 있다. 끝난 컨트롤은 움직이지 않는다.
    if (!IN_FLIGHT.includes(state.phase)) return same;
    const next = fromServer(event.phase);
    if (next.rank < rankOf(state.phase) || next.phase === state.phase) return same;
    return { state: { ...state, phase: next.phase }, fire: false };
  }
  // 진행 중·끝난 뒤의 손 입력은 무시한다.
  if (IN_FLIGHT.includes(state.phase) || TERMINAL.includes(state.phase)) return same;
  if (!enabled) return state.phase === 'idle' ? same : { state: IDLE(state), fire: false };

  switch (event.t) {
    case 'pointerDown':
      if (state.phase !== 'idle' || !(event.travel > 0)) return same;
      return { state: { ...state, phase: 'dragging', progress: 0, originX: event.x, travel: event.travel }, fire: false };
    case 'pointerMove':
      if (state.phase !== 'dragging') return same;
      return { state: { ...state, progress: clamp01((event.x - state.originX) / state.travel) }, fire: false };
    case 'pointerUp':
      if (state.phase !== 'dragging') return same;
      return state.progress >= END ? { state: SENDING(state), fire: true } : { state: IDLE(state), fire: false };
    case 'pointerCancel':
      return state.phase === 'dragging' ? { state: IDLE(state), fire: false } : same;
    case 'keyDown':
      if (state.phase !== 'idle' || event.repeat) return same;
      return { state: { ...state, phase: 'holding', progress: 0, holdStart: event.at }, fire: false };
    case 'tick': {
      if (state.phase !== 'holding' || state.holdStart === null) return same;
      const progress = clamp01((event.at - state.holdStart) / HOLD_MS);
      return progress >= 1 ? { state: SENDING(state), fire: true } : { state: { ...state, progress }, fire: false };
    }
    case 'keyUp':
      return state.phase === 'holding' ? { state: IDLE(state), fire: false } : same;
    case 'blur':
      return state.phase === 'holding' || state.phase === 'dragging' ? { state: IDLE(state), fire: false } : same;
  }
}

/**
 * 손잡이 위치(0–1). 손 입력 중에는 손의 진행, 보낸 뒤에는 서버 상태의 칸(전송 중 ⅓ · 접수됨 ⅔ · 완료 끝),
 * 거부·실패는 제자리(사유는 컨트롤 아래에), 결과 모름은 전송 칸에 멈춘다(완료로도 실패로도 그리지 않는다).
 */
export function handlePosition(state: SlideState): number {
  switch (state.phase) {
    case 'idle':
      return 0;
    case 'dragging':
    case 'holding':
      return state.progress;
    case 'sending':
    case 'unknown':
      return 1 / 3;
    case 'accepted':
      return 2 / 3;
    case 'done':
      return 1;
    case 'refused':
    case 'failed':
      return 0;
  }
}
