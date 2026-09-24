<script lang="ts">
  /**
   * 스파크라인 — 서버가 준 시계열([시각, 값], 오래된 것부터)을 그대로 선으로 잇는다. 축·눈금·점 없이 선만(그림 안에 해석
   * 문장을 넣지 않는다). 점이 둘 미만이면 선 대신 "점 n개"만 보인다. 너비는 칸을 따라 늘고 높이는 고정이다.
   */
  let {
    points,
    height = 28,
    label,
  }: { points: readonly (readonly [string, number])[]; height?: number; label: string } = $props();

  const W = 100;
  const path = $derived.by(() => {
    if (points.length < 2) return null;
    const values = points.map(([, v]) => v);
    const lo = Math.min(...values);
    const hi = Math.max(...values);
    const span = hi - lo || 1;
    const step = W / (points.length - 1);
    return values
      .map((v, i) => `${i === 0 ? 'M' : 'L'}${(i * step).toFixed(2)} ${(height - 2 - ((v - lo) / span) * (height - 4)).toFixed(2)}`)
      .join(' ');
  });
</script>

{#if path}
  <svg class="spark" viewBox="0 0 {W} {height}" preserveAspectRatio="none" style:height="{height}px" role="img" aria-label={label}>
    <path d={path} vector-effect="non-scaling-stroke" />
  </svg>
{:else}
  <span class="few">점 {points.length}개</span>
{/if}

<style>
  .spark {
    display: block;
    width: 100%;
    overflow: visible;
  }

  path {
    fill: none;
    stroke: var(--ink2);
    stroke-width: 1.4;
    stroke-linejoin: round;
  }

  .few {
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
