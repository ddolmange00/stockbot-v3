/**
 * §22 운영 명령 — 화면 여러 곳(Z1 · P-10 · 시스템)이 같이 쓰는 `ui.human_command.v1` 상태와 이 세션의 영수증 기록.
 * 쓰는 화면이 하나라도 열려 있는 동안만 3초마다 다시 받는다(허용 여부·revision 은 러너 상태를 따라 바뀐다).
 * FIXTURE(예제) 모드에서는 받지도 보내지도 않는다 — 예제 봉투로 명령을 낼 일이 없다.
 */
import { desk } from './client.svelte';
import { fetchCommands, type CommandError, type CommandsEnvelope, type Receipt } from './commands';

export type CommandsState =
  | { kind: 'idle' }
  | { kind: 'off'; reason: string }
  | { kind: 'ready'; env: CommandsEnvelope }
  | { kind: 'error'; error: CommandError; env: CommandsEnvelope | null };

const POLL_MS = 3000;
const SESSION_MAX = 20;

class CommandDesk {
  state = $state.raw<CommandsState>({ kind: 'idle' });
  /** 이 세션에서 보낸 명령의 마지막 영수증(늦은 순) — P-10 기록에 서버 기록과 함께 보인다. */
  session = $state.raw<Receipt[]>([]);
  private owners = new Set<string>();
  private timer: ReturnType<typeof setInterval> | null = null;
  private loading = false;

  /** 쓰는 화면이 열릴 때 부른다. 돌려준 함수로 놓는다($effect 정리). */
  demand(owner: string): () => void {
    this.owners.add(owner);
    if (this.owners.size === 1) {
      void this.refresh();
      this.timer = setInterval(() => void this.refresh(), POLL_MS);
    }
    return () => {
      this.owners.delete(owner);
      if (this.owners.size === 0 && this.timer !== null) {
        clearInterval(this.timer);
        this.timer = null;
      }
    };
  }

  async refresh(): Promise<void> {
    if (desk.fixture) {
      this.state = { kind: 'off', reason: '예제(FIXTURE) 모드 — 운영 명령은 실서버에서만' };
      return;
    }
    if (this.loading) return;
    this.loading = true;
    try {
      const got = await fetchCommands();
      if (got.ok) this.state = { kind: 'ready', env: got.value };
      else this.state = { kind: 'error', error: got.error, env: this.state.kind === 'ready' ? this.state.env : null };
    } finally {
      this.loading = false;
    }
  }

  record(receipt: Receipt): void {
    this.session = [receipt, ...this.session.filter((r) => r.command_id !== receipt.command_id)].slice(0, SESSION_MAX);
  }
}

export const commandDesk = new CommandDesk();
