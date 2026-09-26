<script lang="ts">
  /**
   * 차트 칸(A1 · 차트 탭) — `ui.instrument_chart.v1` 봉 + 러너 레벨 + 공시 핀. 시간틀 단추는 서버가 선언한 것만 켜고,
   * 없는 틀(주봉·월봉·분봉)은 서버 사유를 툴팁·한 줄로. 봉이 없으면 서버 사유, 읽지 못한 달이 있으면 그 사실을 적는다.
   */
  import type { ChartEnvelope } from '../../data/instrument';
  import type { FetchError } from '../../data/protocol';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import CandleChart, { type Level, type Mark } from './CandleChart.svelte';

  let {
    env,
    error,
    pending,
    levels = [],
    marks = [],
    height = 380,
    onretry,
    onlevel,
    onmark,
  }: {
    env: ChartEnvelope | null;
    error: FetchError | null;
    pending: boolean;
    levels?: readonly Level[];
    marks?: readonly Mark[];
    height?: number;
    onretry: () => void;
    onlevel?: (key: string | null) => void;
    onmark?: (id: string) => void;
  } = $props();

  const TF_LABEL: Record<string, string> = { D1: '일봉', W1: '주봉', MN1: '월봉', INTRADAY: '분봉' };
  const data = $derived(env?.data ?? null);
  const off = $derived(data?.timeframes.filter((t) => !t.available) ?? []);
</script>

<div class="panel" style:min-height="{height + 64}px">
  {#if data}
    <div class="tfs" role="group" aria-label="시간틀">
      {#each data.timeframes as t (t.tf)}
        <button type="button" class="tf" class:on={t.tf === data.tf} disabled={!t.available} use:tip={t.blank_reason} aria-pressed={t.tf === data.tf}>
          {TF_LABEL[t.tf] ?? t.tf}
        </button>
      {/each}
      <span class="meta tnum">
        {data.bar_count}봉{data.last_trade_date ? ` · 마지막 거래일 ${data.last_trade_date}` : ''}{data.received_at ? ` · 수신 ${kstStamp(data.received_at, now.minute)}` : ''}
      </span>
    </div>
    {#if data.bars && data.bars.length}
      <CandleChart bars={data.bars} {levels} {marks} {height} label="{data.symbol} 일봉 {data.bar_count}개" {onlevel} {onmark} />
    {:else}
      <Blank reason={data.bars_blank_reason} />
    {/if}
    {#if data.completeness === 'PARTIAL'}
      <p class="warn">{data.completeness_blank_reason ?? '일봉 색인 준비 중 — 일부 달의 봉이 빠져 있음'}</p>
    {/if}
    {#if data.unread.length}
      <p class="warn">읽지 못한 달·파일 {data.unread.length}건 — 그 달의 봉은 빠져 있음 · {data.unread.join(' · ')}</p>
    {/if}
    {#each off as t (t.tf)}
      <p class="off">{TF_LABEL[t.tf] ?? t.tf} — {t.blank_reason ?? '사유 미제공'}</p>
    {/each}
  {:else if error}
    <ErrorState {error} {pending} onretry={onretry} />
  {:else}
    <Skeleton width="100%" height="{height}px" />
  {/if}
  {#if data && error}
    <ErrorState {error} {pending} onretry={onretry} compact />
  {/if}
</div>

<style>
  .panel {
    display: grid;
    align-content: start;
    gap: 8px;
    min-width: 0;
  }

  .tfs {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 6px;
  }

  .tf {
    padding: 2px 8px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .tf.on {
    color: var(--ink);
    border-color: var(--ink3);
  }

  .tf:disabled {
    color: var(--ink3);
    border-style: dashed;
    cursor: not-allowed;
  }

  .meta {
    margin-left: auto;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .warn {
    font-size: var(--fs-12);
    color: var(--warn);
    overflow-wrap: anywhere;
  }

  .off {
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
