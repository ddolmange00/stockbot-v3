/**
 * 자동매매 스위치(정민님 2026-10-21) — 서버 값에서 켜짐 · 꺼짐과 그 까닭, 누르면 보낼 순서를 고르는 규칙.
 */
import { describe, expect, it } from 'vitest';
import type { CommandControl, OrderAccount } from '../data/commands';
import { offStep, onSteps, switchView } from './autoSwitch';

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

describe('스위치 상태와 순서', () => {
  it('모의: 열림 = ON · OFF = 일시정지 하나 · ON = (킬 해제) → 재개', () => {
    const open = account('PAPER', control(false, false));
    expect(switchView(open, null)).toEqual({ on: true, why: [] });
    expect(offStep(open)).toBe('PAUSE_NEW_RISK');
    const paused = account('PAPER', control(false, true));
    expect(switchView(paused, null)).toEqual({ on: false, why: ['신규 진입 일시정지'] });
    expect(onSteps(paused, null)).toEqual(['RESUME_NEW_RISK']);
    const killed = account('PAPER', control(true, true));
    expect(switchView(killed, null).why).toEqual(['킬(긴급 차단) 걸림']);
    expect(onSteps(killed, null)).toEqual(['KILL_RELEASE', 'RESUME_NEW_RISK']);
  });

  it('실거래: 켜짐 = 승인 ON · OFF = 실거래 끄기 · ON = (킬 해제) → 실거래 켜기 → (일시정지가 남았으면 재개)', () => {
    const open = account('LIVE', control(false, false));
    expect(switchView(open, 'ON')).toEqual({ on: true, why: [] });
    expect(offStep(open)).toBe('LIVE_DISABLE');
    expect(switchView(open, 'OFF')).toEqual({ on: false, why: ['실거래 꺼짐'] });
    expect(onSteps(open, 'OFF')).toEqual(['LIVE_ENABLE']);
    const killed = account('LIVE', control(true, true));
    expect(onSteps(killed, 'OFF')).toEqual(['KILL_RELEASE', 'LIVE_ENABLE', 'RESUME_NEW_RISK']);
    expect(onSteps(account('LIVE', control(false, true)), 'ON')).toEqual(['RESUME_NEW_RISK']);
  });

  it('제어 기록을 읽지 못하면 켜짐으로 보이지 않는다(판독 불가 + 사유)', () => {
    const unreadable = account('PAPER', { state: 'UNREADABLE', kill_engaged: null, paused: null, reconcile_requested: null, blank_reason: '킬 행 없음' });
    expect(switchView(unreadable, null)).toEqual({ on: null, why: ['제어 기록 판독 불가 — 킬 행 없음'] });
    expect(switchView(account('PAPER', null), null).on).toBeNull();
  });
});
