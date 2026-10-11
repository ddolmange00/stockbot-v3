/**
 * 러너 게이트 미리보기 지금(`ui.runtime_gates.v1`) — 시장 하나를 읽는다. 자동매매 대기 목록 · 후보 서랍 · 종목분석 계획 줄이 같은 시장을
 * 같이 볼 때 30초 안의 답을 나눠 쓴다(같은 판독). 다시 읽는 박자는 쓰는 화면이 정한다(1분). 실패는 지난 답을 지금처럼 남기지 않는다.
 */
import { requestRuntime } from '../../data/client.svelte';
import type { FetchError } from '../../data/protocol';
import type { RuntimeMarket } from '../../data/runtime';
import type { GateItem, GatesData } from '../../data/runtimeGates';

const FRESH_MS = 30_000;

type Got = { data: GatesData | null } | { error: FetchError };

const shared = new Map<RuntimeMarket, { at: number; got: Promise<Got> }>();

function fetchGates(market: RuntimeMarket): Promise<Got> {
  const hit = shared.get(market);
  if (hit && Date.now() - hit.at < FRESH_MS) return hit.got;
  const got = requestRuntime({ kind: 'gates', market }).then((outcome): Got => {
    if (outcome.kind === 'error') return { error: outcome.error };
    const env = outcome.env;
    return { data: env.schema === 'ui.runtime_gates.v1' && env.data.market === market ? env.data : null };
  });
  shared.set(market, { at: Date.now(), got });
  // 실패한 답은 나눠 쓰지 않는다 — 다음 화면이 다시 묻는다.
  void got.then((g) => {
    if ('error' in g && shared.get(market)?.got === got) shared.delete(market);
  });
  return got;
}

export class GatesNow {
  data = $state.raw<GatesData | null>(null);
  error = $state.raw<FetchError | null>(null);
  pending = $state(false);
  private market: RuntimeMarket | null = null;
  private seq = 0;

  /** `market` 을 읽는다(시장이 바뀌면 지난 답을 지운다) — 쓰는 화면의 박자 효과에서 부른다. */
  load(market: RuntimeMarket): void {
    if (market !== this.market) {
      this.market = market;
      this.data = null;
      this.error = null;
    }
    const seq = ++this.seq;
    this.pending = true;
    void fetchGates(market).then((got) => {
      if (seq !== this.seq) return;
      this.pending = false;
      if ('error' in got) {
        this.data = null;
        this.error = got.error;
        return;
      }
      this.error = null;
      this.data = got.data;
    });
  }

  /** 한 후보의 판정 — 미리보기에 없으면 null. */
  of(candidateId: string): GateItem | null {
    return this.data?.preview?.items.find((item) => item.candidate_id === candidateId) ?? null;
  }

  /** 한 종목(배포의 거래소 기호)의 판정들. */
  forSymbol(symbol: string): GateItem[] {
    return this.data?.preview?.items.filter((item) => item.symbol === symbol) ?? [];
  }
}
