/**
 * 자동매매 스위치(정민님 2026-10-21) — 주문 계좌(모의 · 실거래)마다 하나. 이 모듈은 서버 값에서 스위치의 켜짐 · 꺼짐과 그 까닭,
 * 누르면 보낼 명령 순서를 고른다(새 판정을 만들지 않는다 — 킬 · 일시정지 = 러너 제어 판독, 실거래 승인 = 집행의 판독).
 * 하루 손실 한도 줄은 그 원천(러너 관측 파일 · `ui.runtime_observations.v1`)을 FIX-1025 E8 로 지워 함께 뺐다.
 *
 * - 꺼짐(OFF) = 모의: 신규 진입 일시정지(PAUSE_NEW_RISK) · 실거래: 실거래 끄기(LIVE_DISABLE). 둘 다 위험 축소 — 보유의 보호 매도는 계속.
 * - 켜짐(ON) = [킬 해제(킬이 걸렸으면)] → [실거래 켜기(실거래이고 꺼졌으면)] → [재개(모의는 늘 · 실거래는 정지가 남았으면)].
 *   재개는 일시정지가 없어도 받는다(모의 ON 은 늘 재개를 보낸다).
 * - 데스크는 킬을 걸지 않는다(킬 = 러너 · `stockctl`). 사람 주문은 스위치가 꺼져 있어도 나간다(서버 판정).
 */
import type { OrderAccount, SwitchKind } from '../data/commands';

/** 실거래 계좌의 승인 판독(`ui.runtime_live_accounts.v1` approval) — 모의 계좌는 null. */
export type LiveApproval = 'ON' | 'OFF' | 'UNREADABLE' | 'NOT_REPORTED' | null;

export interface SwitchView {
  /** 켜짐 · 꺼짐 — 제어 기록을 읽지 못하면 null(켜짐으로 보이지 않는다). */
  on: boolean | null;
  /** 꺼진(또는 모르는) 까닭 — 서버 값에서 고른 말, 순서 = 킬 · 일시정지 · 실거래 승인. */
  why: string[];
}

const APPROVAL_OFF: Record<Exclude<LiveApproval, 'ON' | null>, string> = {
  OFF: '실거래 꺼짐',
  UNREADABLE: '실거래 승인 기록을 읽지 못함 — 꺼진 것으로 다룸',
  NOT_REPORTED: '실거래 집행이 아직 이 계좌를 적지 않음',
};

export function switchView(o: OrderAccount, approval: LiveApproval): SwitchView {
  const c = o.control;
  if (!c || c.state === 'UNREADABLE' || c.kill_engaged === null || c.paused === null) {
    const why = c?.blank_reason ?? o.control_blank_reason ?? '러너 제어 기록 없음';
    return { on: null, why: [`제어 기록 판독 불가 — ${why}`] };
  }
  const why: string[] = [];
  if (c.kill_engaged) why.push('킬(긴급 차단) 걸림');
  else if (c.paused) why.push('신규 진입 일시정지');
  if (o.lane === 'LIVE' && approval !== 'ON') why.push(approval === null ? APPROVAL_OFF.NOT_REPORTED : APPROVAL_OFF[approval]);
  return { on: why.length === 0, why };
}

/** 꺼짐으로 보낼 명령(하나). */
export function offStep(o: OrderAccount): SwitchKind {
  return o.lane === 'LIVE' ? 'LIVE_DISABLE' : 'PAUSE_NEW_RISK';
}

/** 켜짐으로 보낼 명령 순서(지금 판독 기준 — 보내는 동안 각 단계는 그때의 서버 판정을 다시 본다). */
export function onSteps(o: OrderAccount, approval: LiveApproval): SwitchKind[] {
  const c = o.control;
  const kill = c?.kill_engaged === true;
  const steps: SwitchKind[] = [];
  if (kill) steps.push('KILL_RELEASE');
  if (o.lane === 'LIVE') {
    if (approval !== 'ON') steps.push('LIVE_ENABLE');
    if (kill || c?.paused === true) steps.push('RESUME_NEW_RISK');
  } else steps.push('RESUME_NEW_RISK');
  return steps;
}

/** 위험 축소 명령 — revision 을 모르면 0 을 싣고 원장이 차이를 기록한다(운영 명령과 같은 규칙). */
export function protective(kind: SwitchKind): boolean {
  return kind === 'PAUSE_NEW_RISK' || kind === 'LIVE_DISABLE';
}

/** 러너 제어 기록(revision)을 바꾸는 명령 — 다음 단계는 그 다음 revision 을 읽은 뒤 보낸다. */
export function movesRevision(kind: SwitchKind): boolean {
  return kind === 'PAUSE_NEW_RISK' || kind === 'RESUME_NEW_RISK' || kind === 'KILL_RELEASE';
}
