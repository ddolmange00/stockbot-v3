/**
 * `ui.runtime_live_accounts.v1` 을 실거래 계좌 패널과 자동매매 스위치(실거래 계좌의 켜짐 · 꺼짐)가 같이 쓰는 상태 — 한 번 받아 나눈다.
 * 집행은 30초마다 상태를 다시 쓴다 — 쓰는 화면이 열려 있는 동안 그 박자로 다시 읽는다. 앞 요청이 끝나기 전에는 다시 묻지 않고, 숨은
 * 탭은 묻지 않는다(첫 읽기 제외).
 */
import { requestJson, type RequestError } from '../../data/http';
import { liveAccountsPath, parseLiveAccountsModel, type LiveAccountsEnvelope } from './live';

const POLL_MS = 30_000;

class LiveAccountsDesk {
  model = $state.raw<LiveAccountsEnvelope | null>(null);
  error = $state.raw<RequestError | null>(null);
  // 반응 상태가 아닌 일반 값 — `demand` 를 부르는 효과가 읽어도 다시 돌지 않는다.
  private owners = new Set<string>();
  private timer: ReturnType<typeof setInterval> | null = null;
  private loading = false;
  private loaded = false;

  /** 쓰는 화면이 열릴 때 부른다. 돌려준 함수로 놓는다($effect 정리). */
  demand(owner: string): () => void {
    this.owners.add(owner);
    this.load();
    if (this.timer === null) this.timer = setInterval(() => this.load(), POLL_MS);
    return () => {
      this.owners.delete(owner);
      if (this.owners.size === 0 && this.timer !== null) {
        clearInterval(this.timer);
        this.timer = null;
      }
    };
  }

  load(): void {
    if (this.loading || (this.loaded && document.visibilityState === 'hidden')) return;
    this.loading = true;
    void requestJson(liveAccountsPath(), { method: 'GET' }, parseLiveAccountsModel).then((got) => {
      this.loading = false;
      if (got.ok) {
        this.loaded = true;
        this.model = got.value;
        this.error = null;
      } else this.error = got.error;
    });
  }
}

export const liveAccounts = new LiveAccountsDesk();
