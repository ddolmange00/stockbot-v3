<script lang="ts">
  /**
   * STALE — 호박 칩 "STALE · as-of 10:03 (42분 전)"(§4.6). 일봉 값(시각 없음)이면 거래일 "· 09.22 종가".
   * 값은 호출 쪽에서 흐리게 유지한다(0·빈칸으로 바꾸지 않음). `asOfShown = false` 면 칩은 "STALE" 만 — as-of 는 호출 쪽이 따로 한 줄로
   * 보인다(좁은 타일에서 칩과 시각이 둘 다 잘리지 않게).
   */
  import { ago, kstStamp, tradeDay } from '../../format';
  import { now } from '../../now.svelte';

  let { asOf, tradeDate = null, asOfShown = true }: { asOf: string | null; tradeDate?: string | null; asOfShown?: boolean } = $props();
</script>

<span class="stale">
  <svg viewBox="0 0 12 12" width="12" height="12" aria-hidden="true"><path d="M6 1.5 11 10.5H1Z" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" /><path d="M6 5v2.4" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" /><circle cx="6" cy="8.9" r=".7" fill="currentColor" /></svg>
  STALE
  {#if asOfShown}
    {#if asOf}
      <span class="tnum">· as-of {kstStamp(asOf, now.ms)} ({ago(asOf, now.ms)})</span>
    {:else if tradeDate}
      <span class="tnum">· {tradeDay(tradeDate)} 종가</span>
    {:else}
      <span>· as-of 없음</span>
    {/if}
  {/if}
</span>

<style>
  .stale {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex: none;
    white-space: nowrap;
    font: 500 var(--fs-12) / 1 var(--f-mono);
    color: var(--warn);
    background: var(--warn-soft);
    border-radius: var(--r-chip);
    padding: 2px 4px;
  }
</style>
