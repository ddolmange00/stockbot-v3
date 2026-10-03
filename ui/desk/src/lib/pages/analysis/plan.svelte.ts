/**
 * 지금 계획(`ui.symbol_plan.v1`) — 연 종목 하나의 계획을 받는다. 같은 종목을 30초 안에 다시 열면 받은 값을 쓴다(같은 lake 세대).
 * FIXTURE(예제) 모드에서는 묻지 않는다. 실패는 저절로 다시 보내지 않는다 — 사유를 보이고 [다시]를 기다린다.
 */
import { desk } from '../../data/client.svelte';
import { fetchSymbolPlan, type RequestError, type SymbolPlanData } from '../../data/symbolPlan';

const recent = new Map<string, { data: SymbolPlanData; at: number }>();
const FRESH_MS = 30_000;

export class PlanTracker {
  data = $state.raw<SymbolPlanData | null>(null);
  error = $state.raw<RequestError | null>(null);
  pending = $state(false);
  since = $state<number | null>(null);
  private key: string | null = null;
  private seq = 0;

  set(market: 'KR' | 'US' | null, symbol: string | null): void {
    const key = market && symbol ? `${market}:${symbol}` : null;
    if (key === this.key) return;
    this.key = key;
    this.seq++;
    this.data = null;
    this.error = null;
    this.pending = false;
    this.since = null;
    if (!market || !symbol || desk.fixture) return;
    const hit = recent.get(key as string);
    if (hit && Date.now() - hit.at < FRESH_MS) {
      this.data = hit.data;
      return;
    }
    void this.load(market, symbol);
  }

  retry(): void {
    if (!this.key) return;
    const [market, symbol] = this.key.split(':') as ['KR' | 'US', string];
    recent.delete(this.key);
    void this.load(market, symbol);
  }

  private async load(market: 'KR' | 'US', symbol: string): Promise<void> {
    const seq = ++this.seq;
    this.pending = true;
    this.since = Date.now();
    const got = await fetchSymbolPlan(market, symbol);
    if (seq !== this.seq) return;
    this.pending = false;
    this.since = null;
    if (!got.ok) {
      this.error = got.error;
      return;
    }
    this.error = null;
    this.data = got.value.data;
    recent.set(`${market}:${symbol}`, { data: got.value.data, at: Date.now() });
  }
}
