/**
 * 자동매매 보유 표의 두 칸(정민님 10-19 변경 2 — 가로 스크롤 없는 한 줄, 자세한 관리는 행을 누르면 창으로):
 *
 * - **가까운 손절까지** — 그 로트의 손절선(매도 자리 `ui.sell_slot.v1` `stops[]`: 구조 손절 · TP1 절반 손절, 각 수량) 중 서버가 견준
 *   매수 1호가에서 가장 가까운 것(`distance_bp` 가 가장 작은 것). 거리 · 가까움은 서버 값 — 화면은 고르기만 한다.
 * - **지금 상태** — 서버 코드 몇 개를 짧은 말 하나로: 매도 자리 상태(`state` · 걸린 주문 종류) · 손절선 가까움(`near`) · 강한 저항대
 *   판단(`management.band` — 판단 중인 띠 · 절반 익절 · 돌파 뒤 손절 올림) · 단타 급등 몫(`day_surge.part_taken`). 말의 **우선순위는 화면의
 *   것**(판정이 아니라 서버 코드의 순서): 매도가 움직이는 중 → 걸린 매도 → 손절선 가까움 → 저항대 판단 중 → 익절 뒤 관리 → 보유. 앞의 둘까지
 *   ' · ' 로 잇는다(예: 손절선 근처 · 익절 지정가 걸림).
 */
import type { PositionRow } from '../../data/runtime';
import type { SellSlot, SlotStop } from '../../data/sellSlot';

export interface Nearest {
  stop: SlotStop | null;
  /** 손절선이 없거나 거리를 말하지 못한 까닭. */
  why: string | null;
}

/** 그 로트의 매도 자리(계좌 · 종목이 같은 자리 중 이 로트의 손절선이 든 것). */
export function slotOf(slots: readonly SellSlot[] | null, p: Pick<PositionRow, 'position_id' | 'account_id' | 'instrument_id'>): SellSlot | null {
  if (!slots) return null;
  return slots.find((s) => s.stops.some((st) => st.position_id === p.position_id)) ?? slots.find((s) => s.account_id === p.account_id && s.instrument_id === p.instrument_id) ?? null;
}

/** 이 로트의 가장 가까운 손절선 — 거리(서버)가 있는 것 중 가장 작은 것, 거리가 하나도 없으면 첫 손절선과 그 거리의 사유. */
export function nearestStop(slot: SellSlot | null, positionId: string, slotsWhy: string | null): Nearest {
  if (!slot) return { stop: null, why: slotsWhy ?? '이 로트의 매도 자리 없음 — 손절선을 말하지 못함' };
  const mine = slot.stops.filter((s) => s.position_id === positionId);
  if (!mine.length) return { stop: null, why: '매도 자리에 이 로트의 손절선 없음' };
  const known = mine.filter((s) => s.distance_bp !== null);
  if (!known.length) return { stop: mine[0], why: mine[0].distance_bp_blank_reason ?? '서버가 손절선까지 거리를 내지 않음(이 판본 전 서버)' };
  const stop = known.reduce((a, b) => ((b.distance_bp as number) < (a.distance_bp as number) ? b : a));
  return { stop, why: null };
}

export type HoldingCode =
  | 'SLOT_UNREAD'
  | 'EXITING'
  | 'SWITCHING'
  | 'TP_RESTING'
  | 'HUMAN_RESTING'
  | 'NEAR_STOP'
  | 'BAND_WATCH'
  | 'HALF_TAKEN_TRAIL'
  | 'BREAKOUT_FLOOR'
  | 'SURGE_PART_TAKEN'
  | 'HOLDING';

export const HOLDING_WORD: Readonly<Record<HoldingCode, string>> = {
  SLOT_UNREAD: '매도 자리 못 읽음',
  EXITING: '시스템 매도 진행 중',
  SWITCHING: '매도 바꾸는 중',
  TP_RESTING: '익절 지정가 걸림',
  HUMAN_RESTING: '사람 지정가 걸림',
  NEAR_STOP: '손절선 근처',
  BAND_WATCH: '저항 띠 판단 중',
  HALF_TAKEN_TRAIL: '절반 익절 뒤 트레일',
  BREAKOUT_FLOOR: '돌파 뒤 손절 올림',
  SURGE_PART_TAKEN: '급등 몫 익절 뒤',
  HOLDING: '보유 · 손절 대기',
};

export interface HoldingState {
  codes: HoldingCode[];
  text: string;
  /** 말의 근거(서버 칸 이름과 값). */
  tip: string;
}

/** 지금 상태(모듈 문서의 순서) — 앞의 둘까지. */
export function holdingState(p: Pick<PositionRow, 'management'>, slot: SellSlot | null, nearest: Nearest, slotsWhy: string | null): HoldingState {
  const codes: HoldingCode[] = [];
  const basis: string[] = [];
  if (slot === null || slot.state === null) {
    codes.push('SLOT_UNREAD');
    basis.push(slot?.state_blank_reason ?? slotsWhy ?? '매도 자리 없음');
  } else {
    if (slot.state === 'EXITING') codes.push('EXITING');
    else if (slot.state === 'SWITCHING') codes.push('SWITCHING');
    else if (slot.state === 'TP_LIMIT') codes.push('TP_RESTING');
    else if (slot.state === 'HUMAN_LIMIT') codes.push('HUMAN_RESTING');
    basis.push(`매도 자리 ${slot.state}${slot.order ? ` · ${slot.order.kind}` : ''}`);
  }
  if (nearest.stop?.near === true) {
    codes.push('NEAR_STOP');
    basis.push(`손절선 가까움(${nearest.stop.kind} ${nearest.stop.price} · 가까움 ${nearest.stop.near_stop ?? '—'})`);
  }
  const band = p.management?.band ?? null;
  if (band?.watch) {
    codes.push('BAND_WATCH');
    basis.push(`판단 중인 띠 ${band.watch.lo}–${band.watch.hi}`);
  } else if (band?.half_taken) {
    codes.push('HALF_TAKEN_TRAIL');
    basis.push('강한 저항대 절반 익절 뒤');
  } else if (band?.breakout_floor) {
    codes.push('BREAKOUT_FLOOR');
    basis.push(`돌파 뒤 손절 ${band.breakout_floor}`);
  }
  if (p.management?.day_surge?.part_taken) {
    codes.push('SURGE_PART_TAKEN');
    basis.push('단타 급등 몫 익절 뒤');
  }
  if (!codes.length) codes.push('HOLDING');
  const shown = codes.slice(0, 2);
  return { codes: shown, text: shown.map((c) => HOLDING_WORD[c]).join(' · '), tip: basis.join(' · ') || '매도 자리 비어 있음 · 판단 중인 저항대 없음' };
}
