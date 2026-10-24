/**
 * 자동매매 스위치 한 번 누름 = 명령 몇 개를 차례로(`autoSwitch.ts` 가 고른 순서). 단계마다 그때의 서버 판정(`allowed`)과 revision 을
 * 다시 읽고 보낸다 — 앞 단계가 적용(APPLIED)된 뒤 시작한 명령 표면 조회에서 다음 revision 을 읽는다(앞 조회의 낡은 revision 으로 보내지
 * 않는다). 어느 단계든 거절 · 거부 · 결과 미확정이면 거기서 멈추고 어느 단계인지 말한다(남은 단계는 보내지 않는다).
 */
import { reasonText } from '../blank';
import { commandDesk } from '../data/commands.svelte';
import { newCommandId, type OrderAccount, type SwitchKind } from '../data/commands';
import { say } from '../glossary';
import { movesRevision, protective } from './autoSwitch';
import { CommandSend } from './commandSend.svelte';
import type { ServerPhase } from './slide';

/** 한 단계의 영수증을 기다리는 한도 — 넘으면 결과 미확정으로 멈춘다(명령은 서버 쪽에서 계속될 수 있다). */
const SETTLE_MS = 60_000;
const SETTLE_POLL_MS = 200;

export interface StepFailure {
  kind: SwitchKind;
  /** 몇 번째 단계(1부터). */
  index: number;
  why: string;
  phase: ServerPhase;
}

export class SwitchRun {
  index = $state(0);
  sends = $state.raw<CommandSend[]>([]);
  failed = $state.raw<StepFailure | null>(null);
  done = $state(false);
  started = $state(false);

  constructor(
    readonly accountId: string,
    readonly steps: readonly SwitchKind[],
    readonly reason: string,
  ) {}

  /** 컨트롤 하나가 보이는 서버 상태 — 단계가 남은 동안은 진행, 다 적용되면 APPLIED, 멈추면 그 단계의 상태. */
  get server(): ServerPhase | null {
    if (!this.started) return null;
    if (this.failed) return this.failed.phase;
    if (this.done) return 'APPLIED';
    const current = this.sends[this.sends.length - 1];
    return current?.server === 'RECEIVED' || current?.server === 'DISPATCHED' || current?.server === 'APPLIED' ? 'DISPATCHED' : 'SENDING';
  }

  get inFlight(): boolean {
    return this.started && !this.done && !this.failed;
  }

  dispose(): void {
    this.sends.forEach((s) => s.dispose());
  }

  private fail(kind: SwitchKind, index: number, why: string, phase: ServerPhase = 'FAILED'): void {
    this.failed = { kind, index: index + 1, why, phase };
  }

  /** 한 번만 돈다. */
  async run(): Promise<void> {
    if (this.started) return;
    this.started = true;
    let since = 0;
    let floor: number | null = null;
    for (const [i, kind] of this.steps.entries()) {
      this.index = i;
      const env = i === 0 && commandDesk.state.kind === 'ready' ? commandDesk.state.env : await commandDesk.fresh(since);
      if (!env) return this.fail(kind, i, '명령 표면을 다시 읽지 못함 — 남은 단계를 보내지 않음');
      const data = env.data;
      const acct: OrderAccount | undefined = data.order_accounts.find((o) => o.account_id === this.accountId);
      if (!acct) return this.fail(kind, i, data.order_accounts_blank_reason ?? `주문 계좌 ${this.accountId} 가 명령 표면에 없음`);
      if (floor !== null && (acct.revision === null || acct.revision < floor))
        return this.fail(kind, i, `앞 단계 적용 뒤 revision 이 아직 ${acct.revision ?? '—'} (기다린 값 ${floor}) — 남은 단계를 보내지 않음`);
      const row = acct.commands.find((c) => c.kind === kind);
      if (!row) return this.fail(kind, i, acct.commands_blank_reason ?? '이 계좌 줄에 이 명령이 없음');
      if (!row.allowed) return this.fail(kind, i, `${say('commandBlock', row.block, '보낼 수 없음')} — ${reasonText(row.blank_reason)}`);
      const revision = acct.revision ?? (protective(kind) ? 0 : null);
      if (revision === null) return this.fail(kind, i, `현재 revision 값 없음 — ${reasonText(acct.revision_blank_reason)}`);
      const token = data.csrf_token;
      if (!token) return this.fail(kind, i, reasonText(data.blank_reason));
      const send = new CommandSend(newCommandId(data.limits.id_prefix, Date.now(), Math.random));
      this.sends = [...this.sends, send];
      await send.send(token, { command_id: send.commandId, kind, target: acct.target, expected_revision: revision, reason: this.reason });
      const end = await settle(send);
      if (end !== 'APPLIED') {
        const why = send.refused
          ? `보내지 않음(서버가 보내기 전에 거절) — ${send.refused.code} ${send.refused.message}`
          : send.receipt?.ledger?.rejection
            ? `러너가 거부 — ${send.receipt.ledger.rejection.reason} ${send.receipt.ledger.rejection.detail}`
            : end === 'UNKNOWN'
              ? `결과 미확정 — 명령 기록에서 id ${send.commandId} 로 확인`
              : `결과 ${end}`;
        return this.fail(kind, i, why, end);
      }
      // 다음 판독 = 적용 시각 뒤의 틱이 읽은 표면(FIX-1025 E17 — 서버 시각끼리 비교, 이 브라우저 시계와 어긋나지 않게).
      const applied = Date.parse(send.receipt?.ledger?.applied_at ?? send.receipt?.asked_at ?? '');
      since = Number.isFinite(applied) ? applied : Date.now();
      floor = movesRevision(kind) ? revision + 1 : null;
    }
    this.done = true;
  }
}

/** 영수증이 끝날 때까지(적용 · 거부 · 실패) 또는 거절 · 결과 미확정까지 기다린다. */
async function settle(send: CommandSend): Promise<ServerPhase> {
  const until = Date.now() + SETTLE_MS;
  while (Date.now() < until) {
    if (send.refused) return 'FAILED';
    if (send.receipt?.settled) return send.receipt.phase;
    if (send.unknown === 'unavailable' || send.unknown === 'absent') return 'UNKNOWN';
    await new Promise((resolve) => setTimeout(resolve, SETTLE_POLL_MS));
  }
  return 'UNKNOWN';
}
