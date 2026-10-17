<script lang="ts">
  /**
   * 시장 지도 — 트리맵(DESK-1018 §3.2, 정민님 2026-10-18 결정 9). 섹터 → 분야 → 종목, 넓이 = 시총(또는 오늘 거래대금 · 같은 크기),
   * 색 = 오늘 등락(장중 스윕) · 5세션 · 20세션 수익률(서버 값), 한국 관례 빨강 상승 · 파랑 하락, ±3% 에서 포화.
   * 섹터 머리 누름 = 그 섹터로 확대(Esc = 위로) · 종목 누름 = 선택(관계망이 이어받음) · 두 번 누름 = 종목분석. 범례 구간 누름 = 그 구간 숨김.
   * 칸 나누기는 `treemap.ts`(기하만), 값은 `ui.sector_graph.v1` · `ui.atlas_intraday.v1` 그대로 — 값 없는 칸은 회색 + 사유(0 으로 칠하지 않음).
   */
  import type { SectorGraphData } from '../../../data/atlas';
  import type { AtlasIntradayData } from '../../../data/atlasIntraday';
  import { analysisPath } from '../../../nav';
  import { router } from '../../../router.svelte';
  import Segmented from '../../../widgets/Segmented.svelte';
  import { atlasSelection } from '../selection.svelte';
  import { BUCKETS, bucketOf, HEAD, hit, intensity, layoutMarket, todayOf, type Cell, type ColorBy, type SizeBy } from './treemap';

  let { doc, intraday }: { doc: SectorGraphData; intraday: AtlasIntradayData | null } = $props();

  let size = $state<SizeBy>('mcap');
  let color = $state<ColorBy>('today');
  let focus = $state<string | null>(null);
  let hidden = $state<Set<string>>(new Set());
  let hover = $state<{ cell: Cell; x: number; y: number } | null>(null);
  let box = $state({ w: 0, h: 0 });
  let host: HTMLDivElement | undefined = $state();
  let canvas: HTMLCanvasElement | undefined = $state();

  const turnoverOk = $derived(intraday?.turnover_unit !== null && intraday !== null);
  const sizeOptions = $derived([
    { id: 'mcap' as const, label: '시총' },
    ...(turnoverOk ? [{ id: 'turnover' as const, label: '오늘 거래대금' }] : []),
    { id: 'equal' as const, label: '같은 크기' },
  ]);
  const colorOptions = [
    { id: 'today' as const, label: '오늘' },
    { id: 'w5' as const, label: '5세션' },
    { id: 'w20' as const, label: '20세션' },
  ];
  $effect(() => {
    if (size === 'turnover' && !turnoverOk) size = 'mcap';
  });

  const today = $derived(todayOf(intraday));
  const turnover = $derived(new Map((intraday?.stocks ?? []).map((s) => [s.code, s.turnover])));
  const todayWhy = $derived(
    intraday === null
      ? '장중 스윕 값을 아직 받지 못함'
      : intraday.status === 'NOT_READY'
        ? (intraday.blank_reason ?? '장중 스윕 없음')
        : doc.market === 'US'
          ? '미장 스윕은 시총 상위 표본만 — 이 종목은 스윕 밖'
          : '이 종목의 스윕 행이 아직 없음',
  );
  const layout = $derived(
    box.w > 0 && box.h > 0
      ? layoutMarket(doc, { x: 0, y: 0, w: box.w, h: box.h }, { size, color, turnover, today, todayWhy, focus })
      : { cells: [], left_out: 0 },
  );
  const focusName = $derived(focus === null ? null : (doc.sectors.find((s) => s.id === focus)?.name ?? focus));
  const asOf = $derived(color === 'today' ? (intraday?.as_of ?? null) : null);

  $effect(() => {
    if (!host) return;
    const ro = new ResizeObserver(() => {
      const r = host!.getBoundingClientRect();
      box = { w: Math.floor(r.width), h: Math.floor(r.height) };
    });
    ro.observe(host);
    return () => ro.disconnect();
  });

  function rgbOf(v: string, fb: number[]): number[] {
    const s = v.trim();
    const hex = s.match(/^#([0-9a-f]{6})$/i);
    if (hex) {
      const n = parseInt(hex[1], 16);
      return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
    }
    const m = s.match(/^rgba?\(\s*(\d+)[ ,]+(\d+)[ ,]+(\d+)/i);
    return m ? [Number(m[1]), Number(m[2]), Number(m[3])] : fb;
  }
  const mix = (a: number[], b: number[], t: number) => a.map((x, i) => Math.round(x + (b[i] - x) * t));
  const css = (c: number[]) => `rgb(${c[0]} ${c[1]} ${c[2]})`;

  $effect(() => {
    if (!canvas || !host) return;
    const cells = layout.cells;
    const hide = hidden;
    const s = getComputedStyle(host);
    const pal = {
      bg: rgbOf(s.getPropertyValue('--bg'), [255, 255, 255]),
      s2: rgbOf(s.getPropertyValue('--s2'), [238, 238, 236]),
      line: rgbOf(s.getPropertyValue('--line'), [220, 220, 218]),
      ink: rgbOf(s.getPropertyValue('--ink'), [20, 20, 20]),
      ink2: rgbOf(s.getPropertyValue('--ink2'), [90, 90, 90]),
      up: rgbOf(s.getPropertyValue('--up'), [229, 57, 53]),
      down: rgbOf(s.getPropertyValue('--down'), [30, 110, 230]),
    };
    const sans = s.getPropertyValue('--f-sans').trim() || 'system-ui, sans-serif';
    const dpr = window.devicePixelRatio || 1;
    canvas.width = box.w * dpr;
    canvas.height = box.h * dpr;
    const c = canvas.getContext('2d');
    if (!c) return;
    c.setTransform(dpr, 0, 0, dpr, 0, 0);
    c.fillStyle = css(pal.bg);
    c.fillRect(0, 0, box.w, box.h);
    for (const cell of cells) {
      const r = cell.rect;
      if (cell.kind === 'stock') {
        const b = bucketOf(cell.value ?? null);
        const k = intensity(cell.value ?? null);
        const fill = k === null ? pal.s2 : mix(pal.s2, k >= 0 ? pal.up : pal.down, Math.min(1, Math.abs(k) * 0.85 + 0.1));
        c.globalAlpha = b !== null && hide.has(b) ? 0.12 : 1;
        c.fillStyle = css(fill);
        c.fillRect(r.x, r.y, Math.max(0, r.w - 1), Math.max(0, r.h - 1));
        c.globalAlpha = 1;
        if (r.w >= 46 && r.h >= 26) {
          const strong = k !== null && Math.abs(k) > 0.55;
          c.fillStyle = css(strong ? pal.bg : pal.ink);
          c.font = `500 ${r.w >= 90 && r.h >= 40 ? 12 : 11}px ${sans}`;
          c.textBaseline = 'top';
          c.save();
          c.beginPath();
          c.rect(r.x, r.y, r.w - 1, r.h - 1);
          c.clip();
          c.fillText(cell.name, r.x + 4, r.y + 4);
          if (cell.value !== null && cell.value !== undefined && r.h >= 40) {
            c.font = `400 11px ${sans}`;
            c.fillText(`${cell.value > 0 ? '+' : ''}${cell.value.toFixed(2)}%`, r.x + 4, r.y + 20);
          }
          c.restore();
        }
      } else {
        const head = cell.kind === 'sector' ? HEAD : r.h > HEAD * 3 ? HEAD : 0;
        c.strokeStyle = css(pal.line);
        c.lineWidth = 1;
        c.strokeRect(r.x + 0.5, r.y + 0.5, Math.max(0, r.w - 1), Math.max(0, r.h - 1));
        if (head > 0 && r.w >= 40) {
          c.fillStyle = css(cell.kind === 'sector' ? pal.ink : pal.ink2);
          c.font = `${cell.kind === 'sector' ? 600 : 500} 11px ${sans}`;
          c.textBaseline = 'top';
          c.save();
          c.beginPath();
          c.rect(r.x, r.y, r.w, head);
          c.clip();
          c.fillText(cell.name, r.x + 4, r.y + 2);
          c.restore();
        }
      }
    }
  });

  function at(e: MouseEvent): { cell: Cell | null; x: number; y: number } {
    const r = canvas!.getBoundingClientRect();
    const x = e.clientX - r.left;
    const y = e.clientY - r.top;
    return { cell: hit(layout.cells, x, y), x, y };
  }

  function onmove(e: MouseEvent) {
    const p = at(e);
    hover = p.cell ? { cell: p.cell, x: p.x, y: p.y } : null;
  }

  function onclick(e: MouseEvent) {
    const p = at(e);
    if (!p.cell) return;
    if (p.cell.kind === 'stock') {
      atlasSelection.pick(doc.market, p.cell.id);
      return;
    }
    // 섹터 머리(또는 분야 칸 빈자리) = 그 섹터로 확대.
    if (focus === null) focus = p.cell.sector;
  }

  function ondblclick(e: MouseEvent) {
    const p = at(e);
    if (p.cell?.kind === 'stock') router.navigate(analysisPath(doc.market, p.cell.id));
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && focus !== null) {
      focus = null;
      e.stopPropagation();
    }
  }

  function toggle(id: string) {
    const next = new Set(hidden);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    hidden = next;
  }

  const tipText = $derived.by(() => {
    if (!hover) return null;
    const c = hover.cell;
    if (c.kind !== 'stock') return c.name;
    const row = c.row !== undefined ? doc.rows[c.row] : null;
    const v = c.value === null || c.value === undefined ? (c.why ?? '값 없음') : `${c.value > 0 ? '+' : ''}${c.value.toFixed(2)}%`;
    const field = row ? (doc.fields[row.field]?.name ?? '') : '';
    return `${c.name} · ${c.id} · ${field} · ${v}`;
  });
</script>

<div class="tm">
  <div class="bar">
    <Segmented label="넓이" options={sizeOptions} value={size} onchange={(id) => (size = id)} />
    <Segmented label="색" options={colorOptions} value={color} onchange={(id) => (color = id)} />
    {#if focusName}
      <button type="button" class="up" onclick={() => (focus = null)}>← 전체 시장 · {focusName}</button>
    {/if}
    <span class="legend" role="group" aria-label="등락 구간(누르면 숨김)">
      {#each BUCKETS as b (b.id)}
        <button type="button" class="chip {b.id}" aria-pressed={!hidden.has(b.id)} onclick={() => toggle(b.id)}>{b.label}</button>
      {/each}
    </span>
  </div>
  <p class="note dim">
    {#if asOf}오늘 등락 = 장중 스윕 {asOf} · {/if}{#if layout.left_out > 0}넓이 값이 없어 빠진 종목 {layout.left_out}개 · {/if}{#if size === 'turnover' && intraday?.turnover_blank_reason}{intraday.turnover_blank_reason} · {/if}섹터 머리 누름 = 확대 · 두 번 누름 = 종목분석
  </p>
  <!-- 그림(캔버스)이지만 Esc 로 확대를 되돌린다 — 포커스와 키 처리가 필요하다(LineChart 와 같은 예외). -->
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
  <div class="field" bind:this={host} role="img" aria-label="시장 지도 트리맵" tabindex="0" onkeydown={onkeydown}>
    <canvas bind:this={canvas} style:width="{box.w}px" style:height="{box.h}px" onmousemove={onmove} onmouseleave={() => (hover = null)} onclick={onclick} ondblclick={ondblclick}></canvas>
    {#if hover && tipText}
      <div class="tip" style:left="{Math.min(hover.x + 12, Math.max(0, box.w - 280))}px" style:top="{hover.y + 14}px">{tipText}</div>
    {/if}
  </div>
</div>

<style>
  .tm {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-height: 0;
  }
  .bar {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 16px;
    align-items: center;
  }
  .legend {
    display: inline-flex;
    flex-wrap: wrap;
    gap: 4px;
  }
  .chip {
    font: inherit;
    font-size: 12px;
    padding: 2px 8px;
    border-radius: var(--r-chip, 4px);
    border: 1px solid var(--line);
    background: var(--s1);
    color: var(--ink);
  }
  .chip[aria-pressed='false'] {
    color: var(--ink3);
    text-decoration: line-through;
  }
  .chip.dn3,
  .chip.dn1 {
    border-left: 3px solid var(--down);
  }
  .chip.up1,
  .chip.up3 {
    border-left: 3px solid var(--up);
  }
  .up {
    font: inherit;
    font-size: 13px;
    background: none;
    border: none;
    color: var(--ink);
    cursor: pointer;
    padding: 0;
  }
  .note {
    margin: 0;
    font-size: 12px;
  }
  .dim {
    color: var(--ink2);
  }
  .field {
    position: relative;
    width: 100%;
    height: clamp(420px, 68vh, 900px);
    outline: none;
  }
  canvas {
    display: block;
    cursor: pointer;
  }
  .tip {
    position: absolute;
    max-width: 280px;
    padding: 4px 8px;
    font-size: 12px;
    background: var(--s1);
    border: 1px solid var(--line);
    border-radius: var(--r-chip, 4px);
    color: var(--ink);
    pointer-events: none;
    white-space: normal;
  }
  @media (max-width: 760px) {
    .field {
      height: 70vh;
    }
  }
</style>
