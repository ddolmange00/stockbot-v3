<script lang="ts">
  /**
   * 수급 누적 꺾은선 한 보드(DESK-1101 §5-2 ② 시안 A) — 서버 투자자별 하루 순매수(`investor_market.boards[].rows`, 최근 정산 세션들)를
   * 날짜 순으로 누적한 외국인 · 기관 · 개인 세 선(today.ts flowLines — 빈 날부터는 잇지 않음). 0 선 위 = 누적 순매수, 아래 = 누적 순매도 —
   * 매도가 이어지는지 · 멈췄는지 · 빨라지는지를 기울기로 본다. 금액 = 서버 단위가 백만원으로 검증됐을 때만 억 · 조, 아니면 숫자 그대로.
   * 선은 연출 없이 온전히 그린다(그려 나가기 연출이 Edge 에서 첫 조각만 남기던 결함 — 11-01). 가로 세로 비율 고정(글자가 찌그러지지 않게).
   */
  import type { InvestorFlowRow } from '../../data/briefing';
  import { flowGeom, flowLines, type FlowInvestor } from './today';
  import { krwMillion } from './view';

  let {
    board,
    rows,
    verified,
    w = 640,
    h = 168,
  }: { board: string; rows: readonly InvestorFlowRow[]; verified: boolean; w?: number; h?: number } = $props();

  const LEFT = 56;
  const RIGHT = 72;
  const BOTTOM = 18;
  const lines = $derived(flowLines(rows));
  const g = $derived(flowGeom(lines, w, h - BOTTOM, LEFT, RIGHT));
  const COLOR: Record<FlowInvestor, string> = { foreign: 'var(--pt)', institution: 'var(--ink)', individual: 'var(--ink3)' };
  const sign = (v: number) => (v > 0 ? '+' : v < 0 ? '−' : '');
  const amount = (v: number) => (verified ? krwMillion(v) : `${sign(v)}${Math.abs(v).toLocaleString('ko-KR')}`);
  const md = (d: string) => `${d.slice(5, 7)}.${d.slice(8, 10)}`;
  const aria = $derived.by(() => {
    if (!g) return `${board} 누적 순매수 — 점이 모자람`;
    const ends = g.paths.map((p, i) => `${lines.lines[i].label} ${p.end ? amount(p.end.value) : '—'}`).join(' · ');
    return `${board} 투자자별 누적 순매수 ${md(lines.dates[0])}–${md(lines.dates[lines.dates.length - 1])} ${lines.dates.length}세션 — ${ends}`;
  });
</script>

{#if g}
  <svg class="fc" viewBox="0 0 {w} {h}" role="img" aria-label={aria}>
    <line class="zero" x1={LEFT} x2={w - RIGHT} y1={g.zero} y2={g.zero} />
    {#each [g.hi, 0, g.lo] as t, i (i)}
      {#if i === 1 || t !== 0}
        <text class="ax" x={LEFT - 6} y={g.y(t) + 4} text-anchor="end">{t === 0 ? '0' : amount(t)}</text>
      {/if}
    {/each}
    <text class="ax" x={LEFT} y={h - 4}>{md(lines.dates[0])}</text>
    <text class="ax" x={w - RIGHT} y={h - 4} text-anchor="end">{md(lines.dates[lines.dates.length - 1])}</text>
    {#each g.paths as p (p.key)}
      {#if p.d}
        <path class="ln" d={p.d} style:stroke={COLOR[p.key]} />
        {#if p.end}
          <text class="end tnum" x={p.end.x + 6} y={p.end.y + 4} style:fill={COLOR[p.key]}>{amount(p.end.value)}</text>
        {/if}
      {/if}
    {/each}
  </svg>
{:else}
  <p class="few">{board} — 누적선을 그릴 세션이 모자람({lines.dates.length}세션)</p>
{/if}

<style>
  .fc {
    display: block;
    width: 100%;
    height: auto;
    overflow: visible;
  }

  .zero {
    stroke: var(--line2);
    stroke-width: 1;
  }

  .ax {
    font-family: var(--f-mono);
    font-size: 11px;
    fill: var(--ink3);
  }

  .end {
    font-family: var(--f-mono);
    font-size: 12px;
  }

  /* 선은 연출 없이 처음부터 온전히 그린다. 옛 그려 나가기(pathLength + stroke-dashoffset)도, 끝 상태를 대시 없이 둔 판도, 선 · 그림 전체의
     불투명도 연출도 Edge 에서 이 구획을 애니메이션 초반 프레임 그대로 남겼다(계산된 스타일은 끝 상태인데 화면은 첫 조각 · 흐린 선 — 11-01 화면
     검수, 다른 칠하기가 생겨야 바로잡힘). 연출이 없을 때만 선이 늘 온전했다 — 수급 선은 값이라 연출보다 보이는 것이 먼저다. */
  .ln {
    fill: none;
    stroke-width: 1.8;
    stroke-linejoin: round;
    stroke-linecap: round;
  }

  .few {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

</style>
