<script lang="ts">
  /**
   * T4 세션 시계 — 브라우저 시계를 KST/ET 로 적는다(누르면 전환, 세션 칩을 눌러도 같다). 시계일 뿐 세션 판정이 아니다:
   * 세션은 옆 세션 칩(SessionChip)이 백엔드 값(ui.market_session.v1 — 거래소 달력)만으로 적는다(§4.2).
   * 접근 이름은 시간대가 바뀔 때만 바뀐다(매초 바뀌는 시각을 이름에 넣지 않음).
   */
  import { clockText } from '../format';
  import { now } from '../now.svelte';
  import { prefs } from './prefs.svelte';
  import { tip } from './tooltip.svelte';

  const zone = $derived(prefs.clockZone);
  const other = $derived<'KST' | 'ET'>(zone === 'KST' ? 'ET' : 'KST');
</script>

<!-- 두 시간대를 한 줄에(TERDIEN 시안: "KST 10:42:18 ET 21:42") — 고른 시간대가 앞(초까지), 다른 쪽은 시:분. -->
<button
  type="button"
  class="clock"
  onclick={() => prefs.toggleClockZone()}
  aria-label="{zone} 시계 — 누르면 {other} 먼저"
  use:tip={'브라우저 시계 기준. 누르면 KST ↔ ET 순서'}
>
  <span class="z" aria-hidden="true">{zone}</span>
  <span class="t tnum" aria-hidden="true">{clockText(zone, now.ms)}</span>
  <span class="z" aria-hidden="true">{other}</span>
  <span class="t2 tnum" aria-hidden="true">{clockText(other, now.ms).slice(0, 5)}</span>
</button>

<style>
  .clock {
    display: inline-flex;
    align-items: baseline;
    gap: 5px;
    padding: 4px 6px;
    border-radius: var(--r-chip);
    white-space: nowrap;
    font: 400 12.5px / 1 var(--f-mono);
    font-variant-numeric: tabular-nums;
    transition: background var(--dur-hover) var(--ease);
  }

  .clock:hover {
    background: var(--s2);
  }

  .z {
    color: var(--ink3);
  }

  .t {
    color: var(--ink);
    min-width: 8ch;
  }

  .t2 {
    color: var(--ink);
    min-width: 5ch;
  }
</style>
