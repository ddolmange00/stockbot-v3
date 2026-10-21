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

/** 확인 모달(P-11)이 열려 있을 때의 박자 — 보낸 명령의 결과를 빨리 보인다. */
const POLL_MS = 3000;
/** 단추 줄만 보일 때의 박자 — 명령 상태는 드물게 바뀐다(서버·데스크 부하를 줄이고 페이지 전환이 이 조회를 기다리지 않게). */
const IDLE_POLL_MS = 15_000;
/** 이보다 최근에 받았으면 화면이 새로 열려도 바로 다시 묻지 않는다(마지막 값을 그대로 그린다). */
const FRESH_MS = 10_000;
const SESSION_MAX = 20;

class CommandDesk {
  state = $state.raw<CommandsState>({ kind: 'idle' });
  /** 이 세션에서 보낸 명령의 마지막 영수증(늦은 순) — P-10 기록에 서버 기록과 함께 보인다. */
  session = $state.raw<Receipt[]>([]);
  private owners = new Set<string>();
  private timer: ReturnType<typeof setInterval> | null = null;
  private loading = false;
  private lastAt = 0;
  /** 마지막으로 끝난 조회가 시작된 시각 — `fresh` 가 "이 시각 뒤에 시작한 조회"를 기다리는 데 쓴다. */
  private loadedFrom = 0;

  /** 쓰는 화면이 열릴 때 부른다. 돌려준 함수로 놓는다($effect 정리). */
  demand(owner: string): () => void {
    this.owners.add(owner);
    const urgent = owner.startsWith('p11-');
    if (urgent || this.state.kind !== 'ready' || Date.now() - this.lastAt > FRESH_MS) void this.refresh();
    if (this.timer === null) {
      this.timer = setInterval(() => {
        const modal = [...this.owners].some((o) => o.startsWith('p11-'));
        if (modal || Date.now() - this.lastAt >= IDLE_POLL_MS) void this.refresh();
      }, POLL_MS);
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
      // 이미 꺼짐이면 다시 쓰지 않는다 — `demand` 를 부른 효과가 이 상태를 읽어, 매번 새 값을 쓰면 효과가 끝없이 다시 돈다.
      if (this.state.kind !== 'off') this.state = { kind: 'off', reason: '예제(FIXTURE) 모드 — 운영 명령은 실서버에서만' };
      return;
    }
    if (this.loading) return;
    this.loading = true;
    const started = Date.now();
    try {
      const got = await fetchCommands();
      this.lastAt = Date.now();
      this.loadedFrom = started;
      if (got.ok) this.state = { kind: 'ready', env: got.value };
      else this.state = { kind: 'error', error: got.error, env: this.state.kind === 'ready' ? this.state.env : null };
    } finally {
      this.loading = false;
    }
  }

  /**
   * `since` 뒤에 시작한 조회의 봉투(자동매매 스위치의 다음 단계가 앞 단계 적용 뒤의 revision 을 읽는다). 이미 도는 조회는 그 앞에
   * 시작했을 수 있어 그 결과를 쓰지 않고 다음 조회를 기다린다. 끝내 못 받으면 null.
   */
  async fresh(since: number, tries = 40): Promise<CommandsEnvelope | null> {
    for (let i = 0; i < tries; i++) {
      await this.refresh();
      if (this.loadedFrom >= since && this.state.kind === 'ready') return this.state.env;
      if (this.state.kind === 'off') return null;
      await new Promise((resolve) => setTimeout(resolve, 150));
    }
    return null;
  }

  record(receipt: Receipt): void {
    this.session = [receipt, ...this.session.filter((r) => r.command_id !== receipt.command_id)].slice(0, SESSION_MAX);
  }
}

export const commandDesk = new CommandDesk();
