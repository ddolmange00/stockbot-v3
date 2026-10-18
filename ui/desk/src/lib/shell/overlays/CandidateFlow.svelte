<script lang="ts">
  /**
   * 러너 후보 서랍(P-02)의 종목 투자자 수급(③ R2 — 러너 후보 모델에는 없다). 종목분석 페이지와 **같은 요청**(§19 `ui.instrument.v1`
   * overview `section=flow`, 같은 InstrumentQuery 캐시)을 그대로 읽어 같은 부품(`FlowDays`)으로 그린다 — 새 읽기·새 파서 없음.
   * 기준(정산 거래일 · as-of)은 서버 값. 국장·미장 같은 요청 — 미장처럼 원천이 없으면 서버 사유(`investor_blank_reason`)를 그대로.
   */
  import type { InstrumentRequest } from '../../data/instrument';
  import { describeError } from '../../data/protocol';
  import type { RuntimeMarket } from '../../data/runtime';
  import { kstStamp, tradeDay } from '../../format';
  import { analysisPath } from '../../nav';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import FlowDays from '../../pages/analysis/FlowDays.svelte';
  import { InstrumentQuery } from '../../pages/analysis/query.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';

  let { market, symbol }: { market: RuntimeMarket | null; symbol: string | null } = $props();

  type FlowReq = Extract<InstrumentRequest, { kind: 'overview' }>;
  const flow = new InstrumentQuery<FlowReq>();
  const req = $derived<FlowReq | null>(market && symbol ? { kind: 'overview', market, symbol, section: 'flow' } : null);
  $effect(() => flow.set(req));

  const body = $derived.by(() => {
    const c = flow.state.env?.data.content ?? null;
    return c?.section === 'flow' ? c.body : null;
  });
  const daily = $derived(body?.investor_daily ?? null);
  const asOf = $derived.by(() => {
    if (!daily) return null;
    const parts = [daily.through_session ? `${tradeDay(daily.through_session)} 정산까지` : null, daily.as_of ? `읽은 시각 ${kstStamp(daily.as_of, now.minute)}` : null];
    return parts.filter(Boolean).join(' · ') || null;
  });
</script>

<h3>투자자 수급 <span class="dim">종목분석과 같은 읽기{asOf ? ` · ${asOf}` : ''}</span></h3>
{#if !market || !symbol}
  <p class="dim">종목 코드·시장이 없는 후보 — 수급을 읽을 종목이 정해지지 않음</p>
{:else if flow.state.error && !flow.state.env}
  <p class="dim">수급을 읽지 못함 — {describeError(flow.state.error)} <button type="button" class="retry" onclick={() => req && flow.reload(req)}>다시 시도</button></p>
{:else if !flow.state.env}
  <SkLines lines={3} />
{:else if !body}
  <p class="dim">{flow.state.env.data.blank_reason ?? '분석 정본에 수급 절이 없음 — 서버가 사유를 싣지 않음'}</p>
{:else}
  <FlowDays daily={body.investor_daily} blank={body.investor_blank_reason} href={router.href(analysisPath(market, symbol, 'ownership'))} />
{/if}

<style>
  h3 {
    margin: 18px 0 8px;
    padding-top: 12px;
    border-top: 1px solid var(--line);
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
  }

  h3 .dim {
    margin-left: 6px;
    font-weight: 400;
  }

  .dim {
    color: var(--ink3);
    font-size: var(--fs-13);
    overflow-wrap: anywhere;
  }

  .retry {
    margin-left: 8px;
    font-size: var(--fs-13);
    color: var(--ink2);
    background: none;
    border: 1px solid var(--line);
    border-radius: var(--r-chip);
    padding: 3px 10px;
    cursor: pointer;
  }
</style>
