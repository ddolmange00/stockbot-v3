<script lang="ts">
  /**
   * 레일의 가격 사다리(정민님 10-19 변경 3 — 시나리오 칸 = 사다리 + 상태 한 줄) — 차트에 그린 러너 · 보유 · 매도 자리 선(`levelsOf`,
   * 서버 값)을 한 줄 위에 낮은 값부터 점으로 놓고, 지금 가격(수집기)을 표지로. 아래 줄에 같은 순서로 이름 · 가격. 손절선 가까움(흐린 표지)은
   * 차트에만. 화면은 값을 만들지 않는다 — 위치는 값의 비례일 뿐.
   */
  import { tip } from '../../../shell/tooltip.svelte';
  import type { Level } from '../CandleChart.svelte';
  import { priceText } from '../view';

  let { levels, price = null }: { levels: readonly Level[]; price?: string | null } = $props();

  const W = 400;
  const PAD = 10;
  const rows = $derived(
    levels
      .filter((l) => l.tone !== 'near' && Number.isFinite(Number(l.price)) && Number(l.price) > 0)
      .map((l) => ({ ...l, v: Number(l.price) }))
      .sort((a, b) => a.v - b.v),
  );
  const now = $derived(price !== null && Number(price) > 0 ? Number(price) : null);
  const span = $derived.by(() => {
    const vs = [...rows.map((r) => r.v), ...(now === null ? [] : [now])];
    if (!vs.length) return null;
    const lo = Math.min(...vs);
    const hi = Math.max(...vs);
    return { lo, hi: hi === lo ? lo + 1 : hi };
  });
  const x = (v: number) => (span ? PAD + ((v - span.lo) / (span.hi - span.lo)) * (W - 2 * PAD) : PAD);
  const strong = (t: Level['tone']) => t === 'stop' || t === 'resting';
</script>

{#if rows.length && span}
  <svg viewBox="0 0 {W} 28" class="lad" role="img" aria-label="가격 사다리 — {rows.map((r) => r.label).join(', ')}{now !== null ? `, 지금 ${priceText(String(now))}` : ''}">
    <line x1={PAD} x2={W - PAD} y1="14" y2="14" class="axis" />
    {#each rows as r (r.key)}
      <circle cx={x(r.v)} cy="14" r={strong(r.tone) ? 4 : 3} class="dot {r.tone}" />
    {/each}
    {#if now !== null}<path d="M {x(now) - 5} 3 L {x(now) + 5} 3 L {x(now)} 10 Z" class="now" />{/if}
  </svg>
  <ol class="names tnum">
    {#each rows as r (r.key)}
      <li class:strong={strong(r.tone)} use:tip={r.label}>{r.label}</li>
    {/each}
    {#if now !== null}<li class="nowt">지금 {priceText(String(now))}</li>{/if}
  </ol>
{/if}

<style>
  .lad {
    display: block;
    width: 100%;
    height: auto;
  }

  .axis {
    stroke: var(--line2);
    stroke-width: 2;
  }

  .dot {
    fill: var(--ink3);
  }

  .dot.stop,
  .dot.resting {
    fill: var(--ink);
  }

  .now {
    fill: var(--pt);
  }

  .names {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 12px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .names .strong {
    color: var(--ink);
    font-weight: 600;
  }

  .nowt {
    color: var(--ink);
  }
</style>
