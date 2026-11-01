<script lang="ts">
  /**
   * 지수 타일 작은 차트(DESK-1101 §5-2 시안 A) — 서버 `spark` 점(ui.index_strip.v1) 그대로: 세션 종가는 실선, 서버가 LIVE 로 표시한
   * 지금 값은 마지막 종가에서 이어지는 점선 + 끝 점(종가처럼 보이지 않게). 선 색 = 첫 점 대비 끝 점(상승 빨강 · 하락 파랑).
   * 처음 그릴 때 선이 왼쪽에서 그려진다(1.1s, 기본 상태 = 다 그려진 선 — 애니메이션이 안 돌아도 보인다). 움직임 줄이기면 없음.
   * 가로 세로 비율은 고정(점이 찌그러지지 않게) — 칸 폭을 따라 함께 커진다.
   */
  import type { IndexItem } from '../../data/contracts';
  import { tip } from '../../shell/tooltip.svelte';
  import { sparkCaption, sparkGeom } from './today';

  let { item, w = 160, h = 32 }: { item: IndexItem; w?: number; h?: number } = $props();

  const g = $derived(item.spark ? sparkGeom(item.spark.points, w, h) : null);
  const caption = $derived(sparkCaption(item));
</script>

{#if g}
  <span class="wrap" use:tip={caption}>
    <svg class="sp {g.dir}" viewBox="-2 -1 {w + 4} {h + 2}" role="img" aria-label={caption}>
      <path class="ln" d={g.line} pathLength="1" />
      {#if g.live}<path class="lv" d={g.live} />{/if}
      <circle class="end" class:live={g.end.live} cx={g.end.x} cy={g.end.y} r="2.4" />
    </svg>
  </span>
{/if}

<style>
  .wrap {
    display: block;
    min-width: 0;
  }

  .sp {
    display: block;
    width: 100%;
    height: auto;
    overflow: visible;
  }

  .ln,
  .lv {
    fill: none;
    stroke: var(--ink3);
    stroke-width: 1.5;
    stroke-linejoin: round;
    stroke-linecap: round;
  }

  /* 기본 = 다 그려진 선(대시 없음), 처음 한 번만 그려 나간다 — 대시는 keyframes 안에만(끝 상태에 남으면 Edge 가 선 일부만 그린다, 11-01). */
  .ln {
    animation: draw 1.1s var(--ease) backwards;
  }

  .lv {
    stroke-dasharray: 2 3;
  }

  .end {
    fill: var(--ink3);
  }

  .up .ln,
  .up .lv {
    stroke: var(--up);
  }

  .up .end {
    fill: var(--up);
  }

  .down .ln,
  .down .lv {
    stroke: var(--down);
  }

  .down .end {
    fill: var(--down);
  }

  /* 지금 값 점 = 속이 빈 점(종가 점과 구분). */
  .end.live {
    fill: var(--bg);
    stroke-width: 1.5;
  }

  .up .end.live {
    stroke: var(--up);
  }

  .down .end.live {
    stroke: var(--down);
  }

  .flat .end.live {
    stroke: var(--ink3);
  }

  @keyframes draw {
    from {
      stroke-dasharray: 1;
      stroke-dashoffset: 1;
    }
    to {
      stroke-dasharray: 1;
      stroke-dashoffset: 0;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .ln {
      animation: none;
    }
  }
</style>
