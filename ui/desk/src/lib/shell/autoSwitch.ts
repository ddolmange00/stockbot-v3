/**
 * 자동매매 스위치(정민님 2026-10-21) — 주문 계좌(모의 · 실거래)마다 하나. 이 모듈은 서버 값에서 스위치의 켜짐 · 꺼짐과 그 까닭,
 * 누르면 보낼 명령 순서를 고른다(새 판정을 만들지 않는다 — 킬 · 일시정지 = 러너 제어 판독, 실거래 승인 = 집행의 판독, 하루 손실
 * 한도 = 러너 관측의 사유 문장).
 *
 * - 꺼짐(OFF) = 모의: 신규 진입 일시정지(PAUSE_NEW_RISK) · 실거래: 실거래 끄기(LIVE_DISABLE). 둘 다 위험 축소 — 보유의 보호 매도는 계속.
 * - 켜짐(ON) = [킬 해제(킬이 걸렸으면)] → [실거래 켜기(실거래이고 꺼졌으면)] → [재개(모의는 늘 · 실거래는 정지가 남았으면)].
 *   재개는 일시정지가 없어도 받는다 — 하루 손실 한도 정지(`DAILY_LOSS_LIMIT…`)를 사람이 받아들이는 길이 이것이다.
 * - 데스크는 킬을 걸지 않는다(킬 = 러너 · `stockctl`). 사람 주문은 스위치가 꺼져 있어도 나간다(서버 판정).
 */
import type { OrderAccount, Receipt, SwitchKind } from '../data/commands';
import type { ObservationRow } from '../data/observations';

/** 하루 손실 한도 정지 사유 코드의 머리(러너 신규 위험 거부 사유). */
export const DAILY_LOSS_LIMIT = 'DAILY_LOSS_LIMIT';

/** 실거래 계좌의 승인 판독(`ui.runtime_live_accounts.v1` approval) — 모의 계좌는 null. */
export type LiveApproval = 'ON' | 'OFF' | 'UNREADABLE' | 'NOT_REPORTED' | null;

/** 러너가 적은 하루 손실 한도 정지(계좌 신규 위험 준비 전 관측의 그 사유). */
export interface Hold {
  at: string | null;
  /** 러너 문장 원문. */
  detail: string;
  /** 문장에 적힌 손실 비율(예: `−10.4%`) — 문장에 없으면 null(화면이 계산하지 않는다). */
  loss: string | null;
}

function time(at: string | null | undefined): number | null {
  if (!at) return null;
  const t = Date.parse(at);
  return Number.isFinite(t) ? t : null;
}

function isHoldRow(row: ObservationRow, account: string): boolean {
  return (
    row.kind === 'ACCOUNT_NOT_READY' &&
    row.account === account &&
    (row.codes.some((c) => c.startsWith(DAILY_LOSS_LIMIT)) || (row.detail ?? '').includes(DAILY_LOSS_LIMIT))
  );
}

/**
 * 이 계좌에 지금 걸린 하루 손실 한도 정지 — 러너 관측(`now.accounts`, 그 파일 날짜의 행)의 가장 늦은 그 사유 행이, 그 뒤에 적용된
 * 이 계좌의 재개(명령 기록)보다 늦을 때만. 관측을 못 읽었으면 null(모름 — 스위치 줄이 따로 말한다).
 */
export function holdOf(account: string, rows: readonly ObservationRow[] | null, receipts: readonly Receipt[]): Hold | null {
  if (!rows) return null;
  let newest: ObservationRow | null = null;
  for (const row of rows) {
    if (!isHoldRow(row, account)) continue;
    if (newest === null || (time(row.at) ?? 0) > (time(newest.at) ?? 0)) newest = row;
  }
  if (newest === null) return null;
  const heldAt = time(newest.at);
  const resumed = receipts
    .filter((r) => r.kind === 'RESUME_NEW_RISK' && r.target?.id === account && r.phase === 'APPLIED')
    .map((r) => time(r.ledger?.applied_at ?? r.asked_at))
    .filter((t): t is number => t !== null);
  if (heldAt !== null && resumed.some((t) => t >= heldAt)) return null;
  const detail = newest.detail ?? newest.codes.join(' · ');
  const pct = /[-−]\s*(\d+(?:\.\d+)?)\s*%/.exec(detail);
  return { at: newest.at, detail, loss: pct ? `−${pct[1]}%` : null };
}

/** 하루 손실 한도 줄(스위치 줄에 붙는 말). */
export function holdLine(hold: Hold): string {
  return `하루 손실 한도 도달${hold.loss ? `(${hold.loss})` : ''} — ON 누르면 재개`;
}

export interface SwitchView {
  /** 켜짐 · 꺼짐 — 제어 기록을 읽지 못하면 null(켜짐으로 보이지 않는다). */
  on: boolean | null;
  /** 꺼진(또는 모르는) 까닭 — 서버 · 러너 값에서 고른 말, 순서 = 킬 · 일시정지 · 한도 · 실거래 승인. */
  why: string[];
  /**
   * 러너 관측을 아직(또는 못) 읽어 하루 손실 한도 정지를 모름 — 켜짐으로 보이지 않고 ON(재개)을 보일 수 있다(2026-10-22: 관측 1 MB 가
   * 늦게 오면 정지된 계좌가 ON 으로 보여 ON 버튼이 숨었다). 읽었으면 없음.
   */
  unread?: true;
}

/** 관측을 읽지 못한 동안의 한도 줄. */
export const HOLD_UNREAD = '하루 손실 한도 정지 여부를 아직 읽지 못함 — 정지됐으면 ON 으로 재개';

const APPROVAL_OFF: Record<Exclude<LiveApproval, 'ON' | null>, string> = {
  OFF: '실거래 꺼짐',
  UNREADABLE: '실거래 승인 기록을 읽지 못함 — 꺼진 것으로 다룸',
  NOT_REPORTED: '실거래 집행이 아직 이 계좌를 적지 않음',
};

export function switchView(o: OrderAccount, approval: LiveApproval, hold: Hold | null, holdRead = true): SwitchView {
  const c = o.control;
  if (!c || c.state === 'UNREADABLE' || c.kill_engaged === null || c.paused === null) {
    const why = c?.blank_reason ?? o.control_blank_reason ?? '러너 제어 기록 없음';
    return { on: null, why: [`제어 기록 판독 불가 — ${why}`] };
  }
  const why: string[] = [];
  if (c.kill_engaged) why.push('킬(긴급 차단) 걸림');
  else if (c.paused) why.push('신규 진입 일시정지');
  if (hold) why.push(holdLine(hold));
  else if (!holdRead) why.push(HOLD_UNREAD);
  if (o.lane === 'LIVE' && approval !== 'ON') why.push(approval === null ? APPROVAL_OFF.NOT_REPORTED : APPROVAL_OFF[approval]);
  if (!hold && !holdRead) return { on: why.length === 1 ? null : false, why, unread: true };
  return { on: why.length === 0, why };
}

/** 꺼짐으로 보낼 명령(하나). */
export function offStep(o: OrderAccount): SwitchKind {
  return o.lane === 'LIVE' ? 'LIVE_DISABLE' : 'PAUSE_NEW_RISK';
}

/** 켜짐으로 보낼 명령 순서(지금 판독 기준 — 보내는 동안 각 단계는 그때의 서버 판정을 다시 본다). */
export function onSteps(o: OrderAccount, approval: LiveApproval, hold: Hold | null, holdRead = true): SwitchKind[] {
  const c = o.control;
  const kill = c?.kill_engaged === true;
  const steps: SwitchKind[] = [];
  if (kill) steps.push('KILL_RELEASE');
  if (o.lane === 'LIVE') {
    if (approval !== 'ON') steps.push('LIVE_ENABLE');
    if (kill || c?.paused === true || hold || !holdRead) steps.push('RESUME_NEW_RISK');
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
