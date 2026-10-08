<script lang="ts">
  /**
   * 여러 섹터에 걸친 종목 — 열 = 선언 섹터 12, 행 = 걸친 종목, 채운 점을 가로선으로 잇는다(UpSet 의 행렬 구조를 종목 단위로).
   * 근거 = 서버 `spans`(섹터 ETF 편입으로 걸친 다른 선언 섹터) — 자기 분야의 섹터 점은 그 섹터 대비 값(서버 `vs_sector`)으로 칠하고,
   * ETF 로 걸친 섹터 점은 값이 없으므로 테두리만(그 섹터 대비 값을 만들지 않는다). 사업부문 매출 기준 걸침은 생산자가 없다(계약 공백).
   */
  import type { SectorGraphData } from '../../../data/atlas';
  import { tip } from '../../../shell/tooltip.svelte';
  import ContractGap from '../../../widgets/state/ContractGap.svelte';
  import { pctText } from '../graph';
  import { mcapText } from '../view';
  import { PAIR_WINDOWS, type BridgeRow, type FlowPath } from './model';

  let {
    doc,
    path,
    rows,
    window,
    onpeek,
    onopen,
  }: {
    doc: SectorGraphData;
    path: FlowPath;
    rows: BridgeRow[];
    window: number;
    onpeek: (code: string) => void;
    onopen: (row: number) => void;
  } = $props();

  let picked = $state<string | null>(null);
  let narrow = $state(false);
  let box = $state<HTMLDivElement | undefined>(undefined);
  $effect(() => {
    if (!box) return;
    const ro = new ResizeObserver(() => (narrow = (box?.clientWidth ?? 800) < 560));
    ro.observe(box);
    return () => ro.disconnect();
  });

  const cols = $derived(doc.sectors);
  const N = $derived(cols.length);
  const colIdx = $derived(new Map(cols.map((c, i) => [c.id, i])));
  const counts = $derived(cols.map((c) => rows.filter((r) => r.home === c.id || r.spans.includes(c.id)).length));
  const maxC = $derived(Math.max(1, ...counts));
  const maxCap = $derived(Math.max(1, ...rows.map((r) => r.mcap ?? 0)));
  const wi = $derived(PAIR_WINDOWS.indexOf(window as 20 | 60));
  const tone = (v: number | null) => (v === null ? 'none' : v > 0.0049 ? 'up' : v < -0.0049 ? 'down' : 'flat');

  function homeValue(r: BridgeRow): number | null {
    const row = doc.rows[r.row];
    return wi < 0 ? null : row.vs_sector[wi];
  }

  function peek(r: BridgeRow): void {
    picked = r.code;
    onpeek(r.code);
  }
</script>

<div class="bx" bind:this={box}>
  {#if rows.length === 0}
    <p class="empty">{path.field !== null ? '이 분야' : path.sector !== null ? '이 섹터' : '이 시장'}에는 섹터 ETF 로 다른 섹터에 걸친 종목이 없다.</p>
  {:else}
    <div class="head" class:narrow style:--n={N}>
      <span class="h">종목 · 걸친 곳</span>
      {#if !narrow}<span class="h">시총</span>{/if}
      <div class="cols">
        {#each cols as c, i (c.id)}
          <div class="col" class:cur={c.id === path.sector} title={c.name}>
            {#if !narrow}<i style:height="{Math.max(3, (counts[i] / maxC) * 26)}px"></i>{/if}
            <b class="tnum">{counts[i]}</b>
            <span class="cn" class:vert={narrow}>{c.name}</span>
          </div>
        {/each}
      </div>
      {#if !narrow}<span></span>{/if}
    </div>
    {#each rows as r (r.code)}
      {@const idx = [r.home, ...r.spans].filter((s): s is string => s !== null).map((s) => colIdx.get(s)).filter((v): v is number => v !== undefined)}
      {@const lo = Math.min(...idx)}
      {@const hi = Math.max(...idx)}
      {@const hv = homeValue(r)}
      <div class="row" class:narrow role="button" tabindex="0" aria-current={picked === r.code} style:--n={N} onclick={() => peek(r)} onkeydown={(e) => e.key === 'Enter' && peek(r)}>
        <span class="nm">
          <b>{r.name}</b>
          <small><span class="mono">{r.code}</span> · 섹터 {1 + r.spans.filter((s) => s !== r.home).length}곳 · {doc.fields[r.field]?.name ?? ''}</small>
        </span>
        {#if !narrow}
          <span class="cap"><i style:width="{Math.max(3, Math.sqrt((r.mcap ?? 0) / maxCap) * 60)}px"></i>{mcapText(r.mcap, doc.mcap_unit) ?? '없음'}</span>
        {/if}
        <span class="cells">
          {#if path.sector !== null && colIdx.has(path.sector)}
            <span class="band" style:left="{((colIdx.get(path.sector) ?? 0) / N) * 100}%" style:width="{100 / N}%"></span>
          {/if}
          {#if hi > lo}<span class="ln" style:left="{((lo + 0.5) / N) * 100}%" style:width="{((hi - lo) / N) * 100}%"></span>{/if}
          {#each cols as c (c.id)}
            <span class="cell">
              {#if c.id === r.home}
                <span class="dot home tone-bg-{tone(hv)}" use:tip={`${c.name} — 자기 분야의 섹터 · ${window}세션 섹터 대비 ${pctText(hv, '%p') ?? '값 없음'}`}></span>
              {:else if r.spans.includes(c.id)}
                <span class="dot etf" use:tip={`${c.name} — 섹터 ETF 편입으로 걸침(이 섹터 대비 값은 서버가 내지 않음)`}></span>
              {:else}
                <span class="dot off"></span>
              {/if}
            </span>
          {/each}
        </span>
        {#if !narrow}
          <button type="button" class="go" aria-label="{r.name} 흐름 지도에서 보기" onclick={(e) => { e.stopPropagation(); onopen(r.row); }}>→</button>
        {/if}
      </div>
    {/each}
    <div class="foot">
      <p>{rows.length}종목 · 칠한 점 = 자기 분야의 섹터({window}세션 그 섹터 대비) · 테두리 점 = 섹터 ETF 편입으로 걸친 섹터 · 위 숫자 = 그 섹터에 걸친 종목 수 · 행 누름 = 아래 상세</p>
      <ContractGap field="사업부문 매출 기준 걸침" reason="종목당 분야는 하나 — 사업부문 매출 구성 원천·생산자 없음(§21.3 F)" compact />
    </div>
  {/if}
</div>

<style>
  .bx {
    min-width: 0;
    font-size: var(--fs-13);
  }

  .empty {
    padding: 40px 0;
    color: var(--ink3);
  }

  .head,
  .row {
    display: grid;
    grid-template-columns: 200px 120px minmax(0, 1fr) 30px;
    align-items: center;
  }

  .row.narrow,
  .head.narrow {
    grid-template-columns: 112px minmax(0, 1fr);
  }

  .head {
    position: sticky;
    top: 0;
    z-index: 2;
    padding: 4px 0 8px;
    background: var(--bg);
    border-bottom: 1px solid var(--line);
  }

  .h {
    align-self: end;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .cols,
  .cells {
    display: grid;
    grid-template-columns: repeat(var(--n), minmax(0, 1fr));
  }

  .cols {
    align-items: end;
  }

  .col {
    display: grid;
    justify-items: center;
    gap: 2px;
    padding: 0 2px;
    font-size: var(--fs-12);
    line-height: 1.25;
    color: var(--ink2);
    text-align: center;
  }

  .col i {
    display: block;
    width: 10px;
    border-radius: 2px 2px 0 0;
    background: var(--ink3);
    opacity: 0.55;
  }

  .col.cur {
    color: var(--ink);
    font-weight: 650;
  }

  .col.cur i {
    background: var(--accent);
    opacity: 1;
  }

  .col b {
    font-family: var(--f-mono);
    font-weight: 600;
    color: var(--ink);
  }

  .cn {
    overflow-wrap: anywhere;
  }

  .cn.vert {
    writing-mode: vertical-rl;
    text-orientation: upright;
    letter-spacing: -1px;
    font-size: 11px;
  }

  .row {
    min-height: 46px;
    border-bottom: 1px solid var(--line);
    cursor: pointer;
  }

  .row:hover {
    background: var(--s1);
  }

  .row[aria-current='true'] {
    background: var(--accent-soft);
  }

  .nm {
    min-width: 0;
    padding: 6px 8px 6px 2px;
  }

  .nm b {
    display: block;
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .nm small {
    display: block;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .cap {
    display: flex;
    align-items: center;
    gap: 8px;
    padding-right: 10px;
    font-family: var(--f-mono);
    font-size: var(--fs-12);
    color: var(--ink2);
    white-space: nowrap;
  }

  .cap i {
    flex: none;
    height: 6px;
    border-radius: 3px;
    background: var(--ink3);
    opacity: 0.5;
  }

  .cells {
    position: relative;
    height: 100%;
    align-items: center;
  }

  .band {
    position: absolute;
    top: 0;
    bottom: 0;
    background: var(--s2);
  }

  .ln {
    position: absolute;
    top: 50%;
    height: 2px;
    margin-top: -1px;
    background: var(--ink3);
    opacity: 0.55;
  }

  .cell {
    position: relative;
    display: grid;
    place-items: center;
    height: 100%;
  }

  .dot {
    border-radius: 50%;
  }

  .dot.off {
    width: 8px;
    height: 8px;
    background: var(--line);
  }

  .dot.home {
    width: 16px;
    height: 16px;
  }

  .dot.etf {
    width: 14px;
    height: 14px;
    background: var(--bg);
    border: 2px solid var(--ink2);
  }

  .tone-bg-up {
    background: var(--up);
  }

  .tone-bg-down {
    background: var(--down);
  }

  .tone-bg-flat,
  .tone-bg-none {
    background: var(--ink3);
  }

  .go {
    width: 26px;
    height: 26px;
    border-radius: 50%;
    color: var(--ink3);
  }

  .go:hover {
    background: var(--ink);
    color: var(--bg);
  }

  .foot {
    display: grid;
    gap: 2px;
    padding: 10px 0 4px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .mono {
    font-family: var(--f-mono);
  }
</style>
