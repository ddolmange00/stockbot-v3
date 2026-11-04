<script lang="ts">
  /**
   * 시장 지도 — 트리맵(DESK-1018 §3.2, 정민님 2026-10-18 결정 9 · TERDIEN 시안 AtlasMap 10-19). 섹터 → 분야 → 종목, 넓이 = 시총(또는 오늘 거래대금 · 같은 크기),
   * 색 = 오늘 등락(장중 스윕) · 5세션 · 20세션 수익률(서버 값), 한국 관례 빨강 상승 · 파랑 하락, 보기별 포화 폭(±3 · ±8 · ±15%).
   * 섹터 구분(정민님 10-19 "미장은 섹터 구분이 없다"): 섹터마다 바탕 틈 + 굵은 테두리 + 머리 띠(이름 · 섹터 등락 · 시장 비중, 모두 서버 값) —
   * 칸이 모두 회색(값 없음)이어도 섹터 경계가 보인다. 분야는 머리 없이 틈으로 묶고 이름은 큰 칸 안 보조 글.
   * 섹터 머리 누름 = 그 섹터로 확대(Esc = 위로) · 종목 누름 = 그 종목 관계망(지도 안 `?focus=`, 2026-11-03 정민님 "시장지도에서 종목 눌렀을 때" —
   * 누른 칸이 관계망 가운데 노드 원으로 바뀌며 옮겨 간다, focus/morph.ts) · Enter = 고른 종목(테두리)의 관계망 · 종목분석 = 관계망의 가운데 노드 ·
   * [종목분석 →]. 범례 구간 누름 = 그 구간 숨김.
   * 칸 나누기는 `treemap.ts`(기하만), 값은 `ui.sector_graph.v1` · `ui.atlas_intraday.v1` 그대로 — 값 없는 칸은 회색 + 사유(0 으로 칠하지 않음).
   */
  import type { Snippet } from 'svelte';
  import type { AtlasMarket, SectorGraphData } from '../../../data/atlas';
  import type { AtlasIntradayData } from '../../../data/atlasIntraday';
  import { desk } from '../../../data/client.svelte';
  import { krBreadth } from '../../../data/market_context';
  import { kstStamp } from '../../../format';
  import { mapFocusPath } from '../../../nav';
  import { now } from '../../../now.svelte';
  import { router } from '../../../router.svelte';
  import Segmented from '../../../widgets/Segmented.svelte';
  import { mapFocus, type Mark } from '../focus/morph';
  import { atlasSelection } from '../selection.svelte';
  import { bucketOf, buckets, CAP, GAP, hit, intensity, layoutMarket, sectorChange, sectorHead, sectorShare, todayOf, type Cell, type ColorBy, type SizeBy } from './treemap';

  let { doc, intraday, controls }: { doc: SectorGraphData; intraday: AtlasIntradayData | null; controls?: Snippet } = $props();

  let size = $state<SizeBy>('mcap');
  let color = $state<ColorBy>('today');
  let focus = $state<string | null>(null);
  let hidden = $state<Set<string>>(new Set());
  let hover = $state<{ cell: Cell; x: number; y: number } | null>(null);
  let box = $state({ w: 0, h: 0 });
  let host: HTMLDivElement | undefined = $state();
  let canvas: HTMLCanvasElement | undefined = $state();
  /** 테마가 바뀌면 다시 그린다(캔버스는 토큰을 그릴 때 한 번 읽는다). */
  let theme = $state(0);

  const KR = $derived(doc.market === 'KR');
  const marketName = $derived(KR ? '국장' : '미장');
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
  // 시장을 바꾸면 확대·숨김을 푼다(섹터 id 는 시장마다 같아도 칸은 다르다).
  $effect(() => {
    void doc.market;
    focus = null;
    hidden = new Set();
  });

  const cap = $derived(CAP[color]);
  const bands = $derived(buckets(cap));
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
  const stockCount = $derived(layout.cells.reduce((n, c) => n + (c.kind === 'stock' ? 1 : 0), 0));
  const focusName = $derived(focus === null ? null : (doc.sectors.find((s) => s.id === focus)?.name ?? focus));
  /** 섹터 머리 값(서버) — 섹터 id 마다 한 번. */
  const heads = $derived(
    new Map(
      layout.cells
        .filter((c) => c.kind === 'sector')
        .map((c) => [c.id, { change: sectorChange(doc, c.id, color, intraday), share: sectorShare(doc, c.id) }]),
    ),
  );

  // ── 요약 한 줄(맨 위) — 시장 폭(KR = 시장 맥락 서버 수) · 스윕 상태 · 섹터·종목 수.
  const mc = $derived(desk.marketContext.env?.data ?? null);
  const breadth = $derived(KR && mc ? (['kospi', 'kosdaq'] as const).map((b) => ({ b, v: krBreadth(mc, b) })) : []);
  const sweep = $derived.by(() => {
    if (intraday === null) return { tone: 'muted', text: '장중 스윕 값을 아직 받지 못함' };
    const at = intraday.as_of ? kstStamp(intraday.as_of, now.ms) : null;
    if (intraday.status === 'LIVE') return { tone: 'live', text: `장중 스윕${at ? ` ${at}` : ''}` };
    if (intraday.status === 'STALE') return { tone: 'warn', text: `스윕 지연${at ? ` · 마지막 ${at}` : ''}${intraday.blank_reason ? ` · ${intraday.blank_reason}` : ''}` };
    if (intraday.status === 'CLOSED') return { tone: 'muted', text: intraday.blank_reason ?? `마지막 스윕${at ? ` ${at}` : ''}` };
    return { tone: 'muted', text: `오늘 등락 없음 — ${intraday.blank_reason ?? '장중 스윕 없음'}` };
  });
  const nf = new Intl.NumberFormat('ko-KR');
  const fmtPct = (v: number) => `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(2)}%`;
  const asOf = $derived(color === 'today' ? (intraday?.as_of ? `스윕 ${kstStamp(intraday.as_of, now.ms)}` : null) : doc.as_of ? `종가 기준 ${kstStamp(doc.as_of, now.ms)}` : null);

  $effect(() => {
    if (!host) return;
    const ro = new ResizeObserver(() => {
      const r = host!.getBoundingClientRect();
      box = { w: Math.floor(r.width), h: Math.floor(r.height) };
    });
    ro.observe(host);
    const mo = new MutationObserver(() => (theme += 1));
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'class'] });
    return () => {
      ro.disconnect();
      mo.disconnect();
    };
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
  type Pal = Record<'bg' | 's2' | 's3' | 'line2' | 'ink' | 'ink3' | 'up' | 'down', number[]>;

  /** 칸 색 — 0 근처 = --s3(무채색), 값 없음 = --s2, 그 밖 = 바탕에서 상승/하락 색으로 .16 + .8·세기. 진하면 흰 글자. */
  function fillOf(value: number | null | undefined, pal: Pal): { fill: number[]; light: boolean } {
    const k = intensity(value ?? null, cap);
    if (k === null) return { fill: pal.s2, light: false };
    if (Math.abs(k) < 0.06) return { fill: pal.s3, light: false };
    const a = 0.16 + 0.8 * Math.abs(k);
    return { fill: mix(pal.bg, k >= 0 ? pal.up : pal.down, a), light: a > 0.5 };
  }

  let pal = $state<Pal | null>(null);
  $effect(() => {
    void theme;
    if (!host) return;
    const s = getComputedStyle(host);
    pal = {
      bg: rgbOf(s.getPropertyValue('--bg'), [245, 245, 243]),
      s2: rgbOf(s.getPropertyValue('--s2'), [239, 239, 236]),
      s3: rgbOf(s.getPropertyValue('--s3'), [230, 230, 226]),
      line2: rgbOf(s.getPropertyValue('--line2'), [198, 198, 193]),
      ink: rgbOf(s.getPropertyValue('--ink'), [22, 22, 21]),
      ink3: rgbOf(s.getPropertyValue('--ink3'), [107, 106, 101]),
      up: rgbOf(s.getPropertyValue('--up'), [204, 31, 54]),
      down: rgbOf(s.getPropertyValue('--down'), [26, 98, 204]),
    };
  });

  $effect(() => {
    if (!canvas || !host || !pal) return;
    const cells = layout.cells;
    const hide = hidden;
    const P = pal;
    const s = getComputedStyle(host);
    const sans = s.getPropertyValue('--f-sans').trim() || 'system-ui, sans-serif';
    const mono = s.getPropertyValue('--f-mono').trim() || 'ui-monospace, monospace';
    const dpr = window.devicePixelRatio || 1;
    canvas.width = box.w * dpr;
    canvas.height = box.h * dpr;
    const c = canvas.getContext('2d');
    if (!c) return;
    c.setTransform(dpr, 0, 0, dpr, 0, 0);
    c.fillStyle = css(P.bg);
    c.fillRect(0, 0, box.w, box.h);
    c.textBaseline = 'middle';
    for (const cell of cells) {
      const r = cell.rect;
      if (cell.kind === 'field') continue; // 분야 = 틈(섹터 테두리 색)으로만 보인다.
      if (cell.kind === 'sector') {
        // 굵은 경계: 섹터 칸 전체를 --line2 로 칠하고 자식이 1px 안쪽에 놓여 테두리·틈이 그 색으로 드러난다.
        c.fillStyle = css(P.line2);
        c.fillRect(r.x, r.y, r.w, r.h);
        const head = sectorHead(r);
        if (head <= GAP) continue;
        c.fillStyle = css(P.s3);
        c.fillRect(r.x, r.y, r.w, head - GAP);
        c.save();
        c.beginPath();
        c.rect(r.x, r.y, r.w, head - GAP);
        c.clip();
        const hy = r.y + (head - GAP) / 2;
        c.textAlign = 'left';
        c.font = `600 12px ${sans}`;
        c.fillStyle = css(P.ink);
        // 말줄임 없이 — 들어가는 글만 통째로 그린다(이름이 안 들어가면 테두리만, 이름은 툴팁).
        const right = r.x + r.w - 6;
        const nw = c.measureText(cell.name).width;
        if (r.x + 6 + nw > right) {
          c.restore();
          continue;
        }
        c.fillText(cell.name, r.x + 6, hy);
        let x = r.x + 6 + nw + 8;
        const h = heads.get(cell.id);
        c.font = `500 12px ${mono}`;
        if (h?.change.value !== null && h?.change.value !== undefined) {
          const v = h.change.value;
          const t = fmtPct(v);
          const w = c.measureText(t).width;
          if (x + w <= right) {
            c.fillStyle = css(v > 0 ? P.up : v < 0 ? P.down : P.ink3);
            c.fillText(t, x, hy);
            x += w + 8;
          }
        }
        if (h?.share.value !== null && h?.share.value !== undefined) {
          const t = `${h.share.value.toFixed(h.share.value < 1 ? 1 : 0)}%`;
          const w = c.measureText(t).width;
          if (r.x + r.w - 6 - w > x) {
            c.textAlign = 'right';
            c.fillStyle = css(P.ink3);
            c.fillText(t, r.x + r.w - 6, hy);
          }
        }
        c.restore();
        continue;
      }
      // 종목 칸 — 오른쪽·아래 1px 은 틈(섹터 테두리 색).
      const tw = Math.max(0, r.w - GAP);
      const th = Math.max(0, r.h - GAP);
      const b = bucketOf(cell.value ?? null, cap);
      const f = fillOf(cell.value, P);
      c.globalAlpha = b !== null && hide.has(b) ? 0.14 : 1;
      c.fillStyle = css(f.fill);
      c.fillRect(r.x, r.y, tw, th);
      c.globalAlpha = 1;
      if (b !== null && hide.has(b)) continue;
      const big = tw > 92 && th > 52;
      const mid = tw > 46 && th > 24;
      if (!mid) continue;
      // 이름은 칸 폭에 맞춰 글자 크기를 줄이고(최소 10px), 그래도 안 들어가면 그리지 않는다(말줄임 금지 · 이름은 툴팁).
      const room = tw - 8;
      let fs = Math.round(big ? Math.min(20, 11 + Math.sqrt(tw * th) / 40) : 11);
      c.font = `600 ${fs}px ${sans}`;
      const nw = c.measureText(cell.name).width;
      if (nw > room) fs = Math.max(10, Math.floor((fs * room) / nw));
      c.font = `600 ${fs}px ${sans}`;
      if (c.measureText(cell.name).width > room) continue;
      const lines: { text: string; font: string; size: number }[] = [{ text: cell.name, font: `600 ${fs}px ${sans}`, size: fs }];
      if ((big || th > 38) && cell.value !== null && cell.value !== undefined && th >= fs * 1.25 + 14) {
        const cs = Math.max(11, fs - 3);
        lines.push({ text: fmtPct(cell.value), font: `500 ${cs}px ${mono}`, size: cs });
      }
      if (big && th > 78 && cell.row !== undefined) {
        const field = doc.fields[doc.rows[cell.row].field]?.name;
        c.font = `400 11px ${sans}`;
        if (field && c.measureText(field).width <= room) lines.push({ text: field, font: `400 11px ${sans}`, size: 11 });
      }
      const total = lines.reduce((a, l) => a + l.size * 1.25, 0);
      let y = r.y + th / 2 - total / 2;
      c.save();
      c.beginPath();
      c.rect(r.x + 2, r.y, tw - 4, th);
      c.clip();
      c.textAlign = 'center';
      lines.forEach((l, i) => {
        c.font = l.font;
        c.fillStyle = f.light ? '#fff' : css(P.ink);
        c.globalAlpha = i === 2 ? 0.8 : 1;
        c.fillText(l.text, r.x + tw / 2, y + (l.size * 1.25) / 2);
        y += l.size * 1.25;
      });
      c.globalAlpha = 1;
      c.restore();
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
    hover = p.cell && p.cell.kind !== 'field' ? { cell: p.cell, x: p.x, y: p.y } : null;
  }

  // ─── 종목 칸 → 관계망(시안 A 이어 붙이기) — 누른 칸의 화면 자리 · 칠을 재어 지도 탭에 넘긴다. 칸(모서리 4px)이 가운데 노드 원으로 바뀌며 옮겨 간다 ───
  /** 종목 칸의 화면(뷰포트) 자리 · 칠 — 그려진 그대로(오른쪽 · 아래 틈 뺌). */
  function markOfCell(cell: Cell): Mark | null {
    if (!canvas || !pal || cell.kind !== 'stock') return null;
    const w = Math.max(0, cell.rect.w - GAP);
    const h = Math.max(0, cell.rect.h - GAP);
    if (w <= 0 || h <= 0) return null;
    const c = canvas.getBoundingClientRect();
    return { box: { x: c.left + cell.rect.x, y: c.top + cell.rect.y, w, h }, background: css(fillOf(cell.value, pal).fill), shadow: '', radius: '4px' };
  }
  function openNetwork(cell: Cell): void {
    if (mapFocus.open) mapFocus.open(doc.market, cell.id, markOfCell(cell));
    else router.navigate(mapFocusPath(doc.market, cell.id));
  }
  // 관계망에서 돌아올 때 — 가운데 종목의 칸이 지금 그림에 있으면 그 자리(대역이 내려앉을 곳), 그 종목을 고른 채로.
  $effect(() => {
    const locate = (m: AtlasMarket, code: string, selectIt: boolean): Mark | null => {
      if (doc.market !== m) return null;
      const cell = layout.cells.find((c) => c.kind === 'stock' && c.id === code);
      if (!cell) return null;
      if (selectIt) atlasSelection.pick(m, code);
      return markOfCell(cell);
    };
    mapFocus.locate = locate;
    return () => {
      if (mapFocus.locate === locate) mapFocus.locate = null;
    };
  });

  function onclick(e: MouseEvent) {
    const p = at(e);
    if (!p.cell) return;
    if (p.cell.kind === 'stock') {
      openNetwork(p.cell);
      return;
    }
    // 섹터 머리(또는 분야 칸 빈자리) = 그 섹터로 확대.
    if (focus === null) focus = p.cell.sector;
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && focus !== null) {
      focus = null;
      e.stopPropagation();
    } else if (e.key === 'Enter' && selected) {
      e.preventDefault();
      openNetwork(selected);
    }
  }

  function toggle(id: string) {
    const next = new Set(hidden);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    hidden = next;
  }

  const selected = $derived(atlasSelection.market === doc.market && atlasSelection.code ? (layout.cells.find((c) => c.kind === 'stock' && c.id === atlasSelection.code) ?? null) : null);

  const tipText = $derived.by(() => {
    if (!hover) return null;
    const c = hover.cell;
    if (c.kind === 'sector') {
      const h = heads.get(c.id);
      const ch = h?.change.value !== null && h?.change.value !== undefined ? fmtPct(h.change.value) : (h?.change.why ?? '');
      const sh = h?.share.value !== null && h?.share.value !== undefined ? `시장 비중 ${h.share.value.toFixed(1)}%` : (h?.share.why ?? '');
      return [c.name, ch, sh].filter(Boolean).join(' · ');
    }
    const row = c.row !== undefined ? doc.rows[c.row] : null;
    const v = c.value === null || c.value === undefined ? (c.why ?? '값 없음') : fmtPct(c.value);
    const field = row ? (doc.fields[row.field]?.name ?? '') : '';
    return `${c.name} · ${c.id} · ${field} · ${v}`;
  });
  const swatchTitle = (b: { lo: number; hi: number }) =>
    b.lo === -Infinity ? `${fmtPct(b.hi)} 이하` : b.hi === Infinity ? `${fmtPct(b.lo)} 이상` : `${fmtPct(b.lo)} ~ ${fmtPct(b.hi)}`;
</script>

<div class="tm">
  <p class="sum">
    <span class="lamp tone-{sweep.tone}" aria-hidden="true"></span>
    <span>{marketName}</span>
    {#each breadth as x (x.b)}
      {#if x.v}
        <span class="part">{x.b === 'kospi' ? 'KOSPI' : 'KOSDAQ'} 상승 <b class="m up">{x.v.adv === null ? '?' : nf.format(x.v.adv)}</b> 하락 <b class="m dn">{x.v.dec === null ? '?' : nf.format(x.v.dec)}</b>{#if x.v.unch !== null}{' '}보합 <b class="m">{nf.format(x.v.unch)}</b>{/if}</span>
      {/if}
    {/each}
    <span class="part">섹터 <b class="m">{doc.sectors.filter((s) => s.count > 0).length}</b> · 종목 <b class="m">{nf.format(doc.counts.in_fields)}</b></span>
    <span class="part dim">{sweep.text}</span>
  </p>

  <div class="bar">
    {@render controls?.()}
    <!-- 이름표와 그 단추를 한 덩어리로(넓은 화면 = display: contents 라 배치 그대로, 폰 = 같이 줄을 바꿔 "색"만 줄 끝에 남지 않게). -->
    <span class="grp">
      <span class="lb">크기</span>
      <Segmented label="크기" options={sizeOptions} value={size} onchange={(id) => (size = id)} />
    </span>
    <span class="grp">
      <span class="lb">색</span>
      <Segmented label="색" options={colorOptions} value={color} onchange={(id) => (color = id)} />
    </span>
    <nav class="crumb" aria-label="지도 위치">
      {#if focusName}
        <button type="button" onclick={() => (focus = null)}>{marketName}</button> › <b>{focusName}</b> <span class="dim">› 분야 › 종목</span>
      {:else}
        <b>{marketName}</b> <span class="dim">› 섹터 › 분야 › 종목</span>
      {/if}
    </nav>
  </div>

  <!-- 그림(캔버스)이지만 Esc 로 확대를 되돌린다 — 포커스와 키 처리가 필요하다(LineChart 와 같은 예외). -->
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
  <div class="field" bind:this={host} role="img" aria-label="{marketName} 트리맵 · 섹터 {heads.size} · 종목 {stockCount}" tabindex="0" onkeydown={onkeydown}>
    <canvas bind:this={canvas} style:width="{box.w}px" style:height="{box.h}px" onmousemove={onmove} onmouseleave={() => (hover = null)} onclick={onclick}></canvas>
    {#if selected}
      <span class="ring sel" style:left="{selected.rect.x}px" style:top="{selected.rect.y}px" style:width="{selected.rect.w - GAP}px" style:height="{selected.rect.h - GAP}px" aria-hidden="true"></span>
    {/if}
    {#if hover}
      <span class="ring" class:sector={hover.cell.kind === 'sector'} style:left="{hover.cell.rect.x}px" style:top="{hover.cell.rect.y}px" style:width="{hover.cell.rect.w - (hover.cell.kind === 'stock' ? GAP : 0)}px" style:height="{hover.cell.rect.h - (hover.cell.kind === 'stock' ? GAP : 0)}px" aria-hidden="true"></span>
    {/if}
    {#if hover && tipText}
      <div class="tip" style:left="{Math.min(hover.x + 12, Math.max(0, box.w - 280))}px" style:top="{Math.min(hover.y + 14, Math.max(0, box.h - 40))}px">{tipText}</div>
    {/if}
  </div>

  <div class="legend">
    <span class="scale" role="group" aria-label="등락 구간 — 누르면 그 구간 숨김">
      <span class="m">−{cap}%</span>
      {#each bands as b (b.id)}
        {@const f = pal ? fillOf(b.mid, pal) : null}
        <button type="button" class="sw" aria-pressed={!hidden.has(b.id)} title={swatchTitle(b)} aria-label={swatchTitle(b)} style:background={f ? css(f.fill) : null} onclick={() => toggle(b.id)}></button>
      {/each}
      <span class="m">+{cap}%</span>
    </span>
    <span class="sw-null"><i aria-hidden="true"></i>값 없음</span>
    {#if layout.left_out > 0}<span>넓이 값 없는 종목 <b class="m">{nf.format(layout.left_out)}</b> 제외</span>{/if}
    {#if size === 'turnover' && intraday?.turnover_blank_reason}<span>{intraday.turnover_blank_reason}</span>{/if}
    <span class="m end">{asOf ?? ''}{asOf ? ' · ' : ''}표시 {nf.format(stockCount)} / {nf.format(doc.counts.instruments)}</span>
  </div>
</div>

<style>
  .tm {
    display: flex;
    flex-direction: column;
    min-height: 0;
  }
  .sum {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 14px;
    margin: 0;
    padding: 11px 0;
    border-bottom: 1px solid var(--line);
    font-size: 15px;
    font-weight: 500;
  }
  .sum .part {
    color: var(--ink2);
    font-weight: 400;
    font-size: 14px;
  }
  .sum b {
    font-weight: 600;
    color: var(--ink);
  }
  .sum b.up {
    color: var(--up);
  }
  .sum b.dn {
    color: var(--down);
  }
  .lamp {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    flex: none;
    background: var(--ink3);
  }
  .lamp.tone-live {
    background: var(--live);
  }
  .lamp.tone-warn {
    background: var(--warn);
  }
  .m {
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
  }
  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px 18px;
    padding: 12px 0 10px;
  }
  .grp {
    display: contents;
  }
  .lb {
    font-size: 12px;
    color: var(--ink3);
    margin-right: -10px;
  }
  .crumb {
    margin-left: auto;
    font-size: 13px;
    color: var(--ink2);
  }
  .crumb b {
    color: var(--ink);
    font-weight: 600;
  }
  .crumb button {
    font: inherit;
    color: var(--ink);
    background: none;
    border: 0;
    padding: 0;
    cursor: pointer;
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .dim {
    color: var(--ink3);
  }
  .field {
    position: relative;
    width: 100%;
    height: clamp(480px, 72vh, 960px);
    outline: none;
  }
  .field:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }
  canvas {
    display: block;
    cursor: pointer;
  }
  .ring {
    position: absolute;
    box-sizing: border-box;
    outline: 1px solid var(--ink);
    outline-offset: -1px;
    pointer-events: none;
    transition: opacity var(--dur-hover, 120ms) var(--ease, ease);
  }
  .ring.sector {
    outline-width: 2px;
    outline-offset: -2px;
  }
  .ring.sel {
    outline: 2px solid var(--pt);
    outline-offset: -2px;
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
    z-index: 1;
  }
  .legend {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 20px;
    padding: 10px 0 0;
    font-size: 12px;
    color: var(--ink3);
  }
  .scale {
    display: inline-flex;
    align-items: center;
    gap: 2px;
  }
  .scale .m:first-child {
    margin-right: 4px;
  }
  .scale .m:last-child {
    margin-left: 4px;
  }
  .sw {
    width: 26px;
    height: 12px;
    padding: 0;
    border: 0;
    cursor: pointer;
    transition: opacity var(--dur-hover, 120ms) var(--ease, ease);
  }
  .sw[aria-pressed='false'] {
    opacity: 0.18;
  }
  .sw:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }
  .sw-null {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  .sw-null i {
    display: block;
    width: 12px;
    height: 12px;
    background: var(--s2);
    outline: 1px solid var(--line2);
    outline-offset: -1px;
  }
  .end {
    margin-left: auto;
  }
  @media (max-width: 760px) {
    .tm {
      --fs-12: var(--fs-aux);
    }
    .field {
      height: 70vh;
    }
    /* 폰 조작 줄(2026-10-26 폰 문법): 이름표 + 단추가 한 덩어리로 줄을 바꾼다 · 위치 줄은 자리가 남으면 같은 줄 끝에. 글자 13px 이상. */
    .bar {
      gap: 10px 16px;
    }
    .grp {
      display: inline-flex;
      align-items: center;
      gap: 8px;
    }
    .lb {
      font-size: var(--fs-aux);
      margin-right: 0;
    }
    .crumb {
      margin-left: 0;
    }
    .tip {
      font-size: var(--fs-aux);
    }
    /* 범례 = 13px, 구간 단추는 보이는 띠 14px 그대로 · 누름 자리는 위아래로 넓혀 44px(손가락으로 구간 숨김). */
    .legend {
      gap: 10px 16px;
      font-size: var(--fs-aux);
    }
    .scale {
      gap: 3px;
    }
    .sw {
      position: relative;
      width: 40px;
      height: 14px;
    }
    .sw::after {
      content: '';
      position: absolute;
      inset: -15px 0;
    }
    .sw-null i {
      width: 14px;
      height: 14px;
    }
    .end {
      margin-left: 0;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .ring,
    .sw {
      transition: opacity 150ms;
    }
  }
</style>
