<script lang="ts">
  /**
   * 관심종목 상세의 미니 차트(§5.3 "미니 차트(60일+레벨)") — 고른 행 하나만, 고를 때 한 번 요청한다(목록 행마다 받지 않는다 · §11).
   * 원천 = §19 `ui.symbol_quick.v1`(P-01 과 같은 한 번 요청 — 일봉 달 색인의 최근 60봉 + 러너 카드·보유 레벨). 값은 서버 그대로,
   * 봉이 없으면 서버 사유. 색인이 데워지는 중이면(PARTIAL·NOT_READY) 그 사실을 적고 잠시 뒤 다시 묻는다(20번까지).
   * 차트 코드는 이 파일과 함께 지연 로드된다(WatchTab 이 처음 상세를 그릴 때).
   */
  import type { RuntimeMarket } from '../../data/runtime';
  import { reasonText } from '../../blank';
  import CandleChart from '../analysis/CandleChart.svelte';
  import { InstrumentQuery } from '../analysis/query.svelte';
  import { levelsOf } from '../analysis/view';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';

  let { market, symbol }: { market: RuntimeMarket; symbol: string } = $props();

  const q = new InstrumentQuery<{ kind: 'quick'; market: RuntimeMarket; symbol: string }>();
  const req = $derived({ kind: 'quick' as const, market, symbol });
  $effect(() => q.set(req));

  const d = $derived(q.state.env?.data ?? null);
  const levels = $derived(d ? levelsOf(d.bot.card ? [d.bot.card] : [], d.bot.positions) : []);
  const warming = $derived(d !== null && d.mini.completeness !== 'COMPLETE');

  let retries = 0;
  $effect(() => {
    if (!warming || retries >= 20) return;
    const timer = setTimeout(() => {
      retries += 1;
      q.reload(req);
    }, 1500);
    return () => clearTimeout(timer);
  });
</script>

<div class="mini">
  {#if d}
    {#if d.mini.bars && d.mini.bars.length}
      <CandleChart bars={d.mini.bars} {levels} height={120} interactive={false} initialSpan={60} label="{symbol} 최근 일봉 {d.mini.bars.length}개" />
      <p class="dim tnum">일봉 {d.mini.bars.length}개 · 마지막 거래일 {d.mini.last_trade_date ?? '—'}{levels.length ? ' · 선 = 러너 레벨' : ''}</p>
    {:else}
      <p class="dim">60일 일봉 — {reasonText(d.mini.bars_blank_reason)}</p>
    {/if}
    {#if warming}<p class="warn">{d.mini.completeness_blank_reason}</p>{/if}
    {#if q.state.error}<ErrorState error={q.state.error} pending={q.state.pending} onretry={() => q.reload(req)} compact />{/if}
  {:else if q.state.error}
    <ErrorState error={q.state.error} pending={q.state.pending} onretry={() => q.reload(req)} compact />
  {:else}
    <SkLines lines={3} />
  {/if}
</div>

<style>
  .mini {
    display: grid;
    gap: 4px;
    margin: 4px 0 10px;
    min-width: 0;
  }

  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .warn {
    font-size: var(--fs-12);
    color: var(--ink);
    overflow-wrap: anywhere;
  }
</style>
