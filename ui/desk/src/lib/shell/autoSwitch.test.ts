/**
 * 자동매매 스위치(정민님 2026-10-21) — 서버 값에서 켜짐 · 꺼짐과 그 까닭, 누르면 보낼 순서를 고르는 규칙.
 */
import { describe, expect, it } from 'vitest';
import type { CommandControl, OrderAccount, Receipt } from '../data/commands';
import type { ObservationRow } from '../data/observations';
import { HOLD_UNREAD, holdLine, holdOf, offStep, onSteps, switchView } from './autoSwitch';

function control(kill: boolean, paused: boolean): CommandControl {
  return { state: kill ? 'ENGAGED' : 'CLEAR', kill_engaged: kill, paused, reconcile_requested: false, blank_reason: null };
}

function account(lane: 'PAPER' | 'LIVE', c: CommandControl | null): OrderAccount {
  return {
    lane,
    venue: lane === 'PAPER' ? 'KIS_PAPER' : 'TOSS',
    market: 'KR',
    account_id: lane === 'PAPER' ? 'KR-PAPER-1' : 'KR-LIVE-1',
    target: { kind: 'SYSTEM', id: lane === 'PAPER' ? 'KR-PAPER-1' : 'KR-LIVE-1' },
    revision: 3,
    revision_blank_reason: null,
    control: c,
    control_blank_reason: null,
    commands: [],
    commands_blank_reason: null,
  };
}

function hold(at: string, account = 'KR-PAPER-1', detail = 'DAILY_LOSS_LIMIT: 오늘 손실 -10.4% ≥ 한도 10% — 사람이 재개할 때까지 신규 진입 정지'): ObservationRow {
  return { at, tick_seq: 1, kind: 'ACCOUNT_NOT_READY', market: null, session: null, account, instrument: null, name: null, subject: null, codes: ['DAILY_LOSS_LIMIT'], detail };
}

function resumed(at: string, account = 'KR-PAPER-1'): Receipt {
  return {
    command_id: 'desk-x',
    kind: 'RESUME_NEW_RISK',
    target: { kind: 'SYSTEM', id: account },
    expected_revision: 3,
    reason: 'ON',
    reason_blank_reason: null,
    asked_at: at,
    phase: 'APPLIED',
    in_flight: false,
    settled: true,
    ledger: { state: 'APPLIED', intake: 'ACCEPTED', received_at: at, applied_at: at, expires_at: null, rejection: null, stale_observed: [] },
    ledger_blank_reason: null,
    door_error: null,
    handoff: null,
    handoff_blank_reason: null,
    sized: null,
  };
}

describe('하루 손실 한도 정지(러너 관측의 사유 문장)', () => {
  it('그 계좌의 가장 늦은 DAILY_LOSS_LIMIT 행 — 문장에 적힌 손실 비율만 옮긴다', () => {
    const h = holdOf('KR-PAPER-1', [hold('2026-10-21T01:00:00Z'), hold('2026-10-21T02:00:00Z', 'US-PAPER-1')], []);
    expect(h?.at).toBe('2026-10-21T01:00:00Z');
    expect(h?.loss).toBe('−10.4%');
    expect(holdLine(h!)).toBe('하루 손실 한도 도달(−10.4%) — ON 누르면 재개');
    const bare = holdOf('KR-PAPER-1', [hold('2026-10-21T01:00:00Z', 'KR-PAPER-1', 'DAILY_LOSS_LIMIT')], []);
    expect(bare?.loss).toBeNull();
    expect(holdLine(bare!)).toBe('하루 손실 한도 도달 — ON 누르면 재개');
  });

  it('그 뒤에 적용된 재개가 있으면 정지는 받아들여진 것 · 관측을 못 읽으면 모름(null)', () => {
    expect(holdOf('KR-PAPER-1', [hold('2026-10-21T01:00:00Z')], [resumed('2026-10-21T01:30:00Z')])).toBeNull();
    expect(holdOf('KR-PAPER-1', [hold('2026-10-21T02:00:00Z')], [resumed('2026-10-21T01:30:00Z')])).not.toBeNull();
    expect(holdOf('KR-PAPER-1', [hold('2026-10-21T01:00:00Z')], [resumed('2026-10-21T01:30:00Z', 'US-PAPER-1')])).not.toBeNull();
    expect(holdOf('KR-PAPER-1', null, [])).toBeNull();
    const other: ObservationRow = { ...hold('2026-10-21T01:00:00Z'), codes: ['BROKER_CASH_STALE'], detail: 'BROKER_CASH_STALE' };
    expect(holdOf('KR-PAPER-1', [other], [])).toBeNull();
  });
});

describe('스위치 상태와 순서', () => {
  it('모의: 열림 = ON · OFF = 일시정지 하나 · ON = (킬 해제) → 재개', () => {
    const open = account('PAPER', control(false, false));
    expect(switchView(open, null, null)).toEqual({ on: true, why: [] });
    expect(offStep(open)).toBe('PAUSE_NEW_RISK');
    const paused = account('PAPER', control(false, true));
    expect(switchView(paused, null, null)).toEqual({ on: false, why: ['신규 진입 일시정지'] });
    expect(onSteps(paused, null, null)).toEqual(['RESUME_NEW_RISK']);
    const killed = account('PAPER', control(true, true));
    expect(switchView(killed, null, null).why).toEqual(['킬(긴급 차단) 걸림']);
    expect(onSteps(killed, null, null)).toEqual(['KILL_RELEASE', 'RESUME_NEW_RISK']);
  });

  it('하루 손실 한도 정지는 일시정지가 아니어도 OFF — ON 이 재개를 보낸다', () => {
    const open = account('PAPER', control(false, false));
    const h = holdOf('KR-PAPER-1', [hold('2026-10-21T01:00:00Z')], [])!;
    expect(switchView(open, null, h)).toEqual({ on: false, why: ['하루 손실 한도 도달(−10.4%) — ON 누르면 재개'] });
    expect(onSteps(open, null, h)).toEqual(['RESUME_NEW_RISK']);
  });

  it('실거래: 켜짐 = 승인 ON · OFF = 실거래 끄기 · ON = (킬 해제) → 실거래 켜기 → (정지가 남았으면 재개)', () => {
    const open = account('LIVE', control(false, false));
    expect(switchView(open, 'ON', null)).toEqual({ on: true, why: [] });
    expect(offStep(open)).toBe('LIVE_DISABLE');
    expect(switchView(open, 'OFF', null)).toEqual({ on: false, why: ['실거래 꺼짐'] });
    expect(onSteps(open, 'OFF', null)).toEqual(['LIVE_ENABLE']);
    const killed = account('LIVE', control(true, true));
    expect(onSteps(killed, 'OFF', null)).toEqual(['KILL_RELEASE', 'LIVE_ENABLE', 'RESUME_NEW_RISK']);
    expect(onSteps(account('LIVE', control(false, true)), 'ON', null)).toEqual(['RESUME_NEW_RISK']);
  });

  it('관측을 아직 못 읽으면 켜짐으로 보이지 않고 ON(재개)을 보인다(2026-10-22 ON 버튼 숨김)', () => {
    const open = account('PAPER', control(false, false));
    expect(switchView(open, null, null, false)).toEqual({ on: null, why: [HOLD_UNREAD], unread: true });
    expect(onSteps(open, null, null, false)).toEqual(['RESUME_NEW_RISK']);
    const paused = account('PAPER', control(false, true));
    expect(switchView(paused, null, null, false)).toEqual({ on: false, why: ['신규 진입 일시정지', HOLD_UNREAD], unread: true });
    expect(onSteps(account('LIVE', control(false, false)), 'ON', null, false)).toEqual(['RESUME_NEW_RISK']);
  });

  it('제어 기록을 읽지 못하면 켜짐으로 보이지 않는다(판독 불가 + 사유)', () => {
    const unreadable = account('PAPER', { state: 'UNREADABLE', kill_engaged: null, paused: null, reconcile_requested: null, blank_reason: '킬 행 없음' });
    expect(switchView(unreadable, null, null)).toEqual({ on: null, why: ['제어 기록 판독 불가 — 킬 행 없음'] });
    expect(switchView(account('PAPER', null), null, null).on).toBeNull();
  });
});
