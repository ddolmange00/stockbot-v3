/**
 * 명령 하나를 보내고 결과를 따라가는 상태(plan/UI.md §22 · STAGE-BOUNDARIES §9-6) — 운영 명령 모달(P-11), 실거래 켜기 패널,
 * 주문 창이 같이 쓴다. 보낸 뒤의 상태는 서버 영수증(phase)만 따른다: 시간으로 채우는 진행 없음.
 *
 * - 서버가 보내기 전에 거절(JSON 오류 코드) = `refused` — 원장 행 없음.
 * - 연결 끊김 · 시간 초과 · 응답 형식 불일치 · 코드 없는 5xx = 받았는지 모름 → 명령 id 로 영수증을 다시 묻는다(`unknown`).
 *   끝내 못 받으면 "확인 불가"로 멈춘다 — 보냈다고도 안 보냈다고도 말하지 않는다.
 */
import { commandDesk } from '../data/commands.svelte';
import { fetchReceipt, postCommand, type CommandBody, type CommandError, type OrderBody, type Receipt } from '../data/commands';
import type { ServerPhase } from './slide';

const POLL_MS = 250;
const CONFIRM_TRIES = 10;
const CONFIRM_MS = 1000;

/** POST 가 서버의 JSON 오류 코드로 거절됐는가(= 보내기 전에 거절). 작업 실패(COMMAND_TASK_FAILED)는 받았는지 모르는 쪽. */
export function refusedBeforeSending(error: CommandError): boolean {
  return error.status >= 400 && /^[A-Z][A-Z_]+$/.test(error.code) && error.code !== 'COMMAND_TASK_FAILED';
}

export class CommandSend {
  server = $state<ServerPhase | null>(null);
  receipt = $state.raw<Receipt | null>(null);
  refused = $state.raw<CommandError | null>(null);
  fired = $state(false);
  /** 보냈는지 · 결과가 무엇인지 모르는 동안 — 명령 id 로 영수증을 다시 묻는다. */
  unknown = $state<null | 'checking' | 'unavailable' | 'absent'>(null);
  lastError = $state.raw<CommandError | null>(null);
  private polling: ReturnType<typeof setTimeout> | null = null;

  constructor(readonly commandId: string) {}

  /** 한 번만 보낸다(같은 id 를 두 번 보내지 않는다 — 서버도 같은 id 엔 첫 판정을 돌려준다). */
  async send(token: string, body: CommandBody | OrderBody): Promise<void> {
    if (this.fired) return;
    this.fired = true;
    const got = await postCommand(token, body);
    if (got.ok) this.follow(got.value.data);
    else if (refusedBeforeSending(got.error)) {
      this.refused = got.error;
      this.server = 'FAILED';
    } else {
      this.lastError = got.error;
      this.confirm(0);
    }
  }

  /** 화면이 닫힐 때 — 다시 묻기를 멈춘다(명령은 서버 쪽에서 계속된다). */
  dispose(): void {
    if (this.polling) clearTimeout(this.polling);
    this.polling = null;
  }

  private follow(next: Receipt): void {
    this.unknown = null;
    this.receipt = next;
    this.server = next.phase;
    commandDesk.record(next);
    if (next.settled) {
      void commandDesk.refresh();
      return;
    }
    this.polling = setTimeout(async () => {
      const got = await fetchReceipt(next.command_id);
      if (got.ok) this.follow(got.value.data);
      else {
        // 영수증을 못 받았다고 명령이 없던 일이 되지 않는다 — 결과를 모름으로 두고 id 로 다시 묻는다.
        this.lastError = got.error;
        this.confirm(0);
      }
    }, POLL_MS);
  }

  /** 404 = 서버에 이 id 의 사유 · 원장 기록이 모두 없음 — 그래도 "보내지 않음"이라 하지 않는다(표면 재기동 뒤일 수 있다). */
  private confirm(attempt: number): void {
    this.unknown = 'checking';
    this.polling = setTimeout(
      async () => {
        const got = await fetchReceipt(this.commandId);
        if (got.ok) return this.follow(got.value.data);
        this.lastError = got.error;
        if (got.error.status === 404) {
          this.unknown = 'absent';
          this.server = 'UNKNOWN';
          return;
        }
        if (attempt + 1 >= CONFIRM_TRIES) this.unknown = 'unavailable';
        else this.confirm(attempt + 1);
      },
      attempt === 0 ? 0 : CONFIRM_MS,
    );
  }
}
