<script lang="ts">
  /**
   * P-09 비교 한 칸의 종목 요약(§19 `ui.symbol_quick.v1` — P-01 과 같은 한 번 요청): 60일 일봉(종목마다 자기 가격 축 — 정규화
   * 생산자가 없어 정규화하지 않는다) · 밸류에이션(분석 정본 PER·PBR·EPS 원값) · 최근 이벤트 3(→ P-06). 값은 서버 그대로,
   * 없는 칸은 서버 사유. 색인이 아직 데워지는 중이면(PARTIAL·NOT_READY) 그 사실을 적고 잠시 뒤 다시 묻는다.
   */
  import { NO_REASON } from '../../blank';
  import type { RuntimeMarket } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import CandleChart from '../../pages/analysis/CandleChart.svelte';
  import { InstrumentQuery } from '../../pages/analysis/query.svelte';
  import { field, numberText } from '../../pages/analysis/view';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import { overlays } from '../overlay.svelte';

  let { market, symbol }: { market: RuntimeMarket; symbol: string } = $props();

  const q = new InstrumentQuery<{ kind: 'quick'; market: RuntimeMarket; symbol: string }>();
  const req = $derived({ kind: 'quick' as const, market, symbol });
  $effect(() => q.set(req));

  const d = $derived(q.state.env?.data ?? null);
  const val = $derived(d?.header?.valuation ?? null);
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

  function openEvent(id: string) {
    overlays.open('modal', { type: 'instrumentEvent', market, symbol, id });
  }

  const text = (v: unknown) => (v === null || v === undefined ? '—' : numberText(v));
</script>

<div class="cell">
  {#if d}
    <div class="blk">
      <p class="lbl">60일 일봉 <span class="dim">· 종목별 자기 축(정규화 없음)</span></p>
      {#if d.mini.bars && d.mini.bars.length}
        <CandleChart bars={d.mini.bars} formingLast={d.mini.forming_last} height={96} interactive={false} initialSpan={60} label="{symbol} 최근 일봉 {d.mini.bars.length}개" />
        <p class="dim tnum">{d.mini.bars.length}봉 · 마지막 거래일 {d.mini.last_trade_date ?? '—'}</p>
      {:else}
        <p class="dim">{d.mini.bars_blank_reason ?? `일봉 없음 — ${NO_REASON}`}</p>
      {/if}
      {#if warming}<p class="warn">{d.mini.completeness_blank_reason}</p>{/if}
    </div>
    <div class="blk">
      <p class="lbl">밸류에이션 <span class="dim">· 종목분석</span></p>
      {#if val && val.value !== null}
        <p class="tnum">PER {text(field(val.value, 'per'))} · PBR {text(field(val.value, 'pbr'))} · EPS {text(field(val.value, 'eps'))}</p>
        {#if val.as_of}<p class="dim tnum">as-of {kstStamp(val.as_of, now.minute)}</p>{/if}
      {:else}
        <p class="dim">{val?.blank_reason ?? d.analysis_blank_reason ?? '종목분석 없음'}</p>
      {/if}
    </div>
    <div class="blk">
      <p class="lbl">최근 이벤트</p>
      {#each d.recent_events as e (e.id)}
        <button type="button" class="ev" onclick={() => openEvent(e.id)}>
          <span class="dim tnum">{e.at ? kstStamp(e.at, now.minute) : (e.date ?? '')}</span> {e.title ?? e.id}
        </button>
      {:else}
        <p class="dim">{d.analysis_blank_reason ?? '최근 이벤트 없음'}</p>
      {/each}
    </div>
    {#if q.state.error}<ErrorState error={q.state.error} pending={q.state.pending} onretry={() => q.reload(req)} compact />{/if}
  {:else if q.state.error}
    <ErrorState error={q.state.error} pending={q.state.pending} onretry={() => q.reload(req)} compact />
  {:else}
    <SkLines lines={5} />
  {/if}
</div>

<style>
  .cell {
    display: grid;
    gap: 10px;
    min-width: 0;
  }

  .blk {
    display: grid;
    gap: 4px;
    font-size: var(--fs-14);
  }

  .lbl {
    font-size: var(--fs-12);
    color: var(--ink3);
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

  .ev {
    text-align: left;
    font-size: var(--fs-13);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .ev:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
</style>
