<script lang="ts">
  /**
   * 세로 가격 축(보유 · 후보 상세 공용) — 왼쪽 세로선 위 눈금(실제 위치), 글자는 줄 간격 20 보다 가깝게 붙지 않게 민 자리(꺾인 가는 선으로
   * 잇는다). 색은 뜻에만: 익절 · 목표 = 상승색, 손절 = 하락색, 현재가 = 지금 선(클레이), 나머지는 잉크 단계. 위치는 배치일 뿐 값이 아니다.
   */
  import { tip } from '../../../shell/tooltip.svelte';
  import { priceText } from '../../analysis/view';
  import { labelSlots, type AxisLevel } from '../../auto/holdings';

  let { levels, label, minHeight = 150 }: { levels: readonly AxisLevel[]; label: string; minHeight?: number } = $props();

  const GAP = 20;
  const height = $derived(Math.max(minHeight, levels.length * GAP));
  const slots = $derived(labelSlots(levels.map((x) => x.pos), height, GAP));
</script>

{#if levels.length}
  <div class="axis" aria-label={label}>
    <div class="plot" style:height="{height}px">
      <svg class="ticks" width="28" {height} viewBox="0 0 28 {height}" aria-hidden="true">
        <line x1="6" x2="6" y1="0" y2={height} class="rail" />
        {#each levels as a, i (a.key)}
          {@const ty = Math.round((1 - a.pos) * (height - 1)) + 0.5}
          <line x1="1" x2="11" y1={ty} y2={ty} class="t {a.tone}" />
          <polyline points="11,{ty} 18,{ty} 26,{slots[i]}" class="c" />
        {/each}
      </svg>
      <ol class="labs">
        {#each levels as a, i (a.key)}
          <li class="lab {a.tone}" style:top="{slots[i]}px" use:tip={a.hint}>
            <span class="ln">{a.label}</span><span class="px tnum">{priceText(a.price)}</span>
          </li>
        {/each}
      </ol>
    </div>
  </div>
{/if}

<style>
  .axis {
    min-width: 0;
  }

  /* 위 · 아래 끝 글자가 축 밖으로 반 줄 나가므로 그만큼 띄운다. */
  .plot {
    position: relative;
    margin: 10px 0;
  }

  .ticks {
    position: absolute;
    left: 0;
    top: 0;
    overflow: visible;
  }

  .rail {
    stroke: var(--line2);
    stroke-width: 2;
  }

  .t {
    stroke-width: 2;
    stroke: var(--ink2);
  }

  .c {
    fill: none;
    stroke-width: 1;
    stroke: var(--line2);
  }

  .t.tp {
    stroke: var(--up);
  }

  .t.h {
    stroke: var(--down);
  }

  .t.now {
    stroke: var(--pt);
  }

  .t.avg,
  .t.e {
    stroke: var(--ink);
  }

  /* 끝난 사다리 다리(체결 · 취소 · 폐기) — 흐린 색. */
  .t.legoff {
    stroke: var(--line2);
  }

  .lab.legoff .ln,
  .lab.legoff .px {
    color: var(--ink3);
  }

  .labs {
    position: absolute;
    inset: 0 0 0 30px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .lab {
    position: absolute;
    left: 0;
    right: 0;
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 8px;
    transform: translateY(-50%);
    font-size: var(--fs-13);
    line-height: 18px;
    white-space: nowrap;
  }

  .ln {
    color: var(--ink2);
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .px {
    font-family: var(--f-mono);
    color: var(--ink);
  }

  .lab.tp .px {
    color: var(--up);
  }

  .lab.h .px {
    color: var(--down);
  }

  .lab.now .ln,
  .lab.now .px {
    color: var(--pt-ink);
  }

  .lab.avg .ln,
  .lab.e .ln {
    color: var(--ink);
  }
</style>
