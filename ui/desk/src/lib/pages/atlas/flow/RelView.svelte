<script lang="ts">
  /**
   * 공급·경쟁 관계 — 가운데 기업 하나(왼쪽 목록 = 지금 범위의 시총 큰 종목), 위 = 같은 분야 동종(서버 분야 소속, 시총 순),
   * 아래 = 서버 선(같은 발행사 · 연계 자산), 왼쪽·오른쪽 = 공급사·주요 고객 자리(생산자 없음 — 서버 edge_kinds 사유 그대로).
   * 구성은 Bloomberg SPLC(가운데 기업 · 공급사 · 고객 · 경쟁사)를 따랐다. 선 굵기·거리는 세기를 뜻하지 않는다.
   * 클릭 = 선택(카드 · 아래 상세). 가운데 바꾸기는 [가운데에 놓기] 로만 — 같은 종목은 제자리에서 새 자리로 미끄러진다.
   */
  import type { SectorGraphData } from '../../../data/atlas';
  import { analysisPath } from '../../../nav';
  import { router } from '../../../router.svelte';
  import { pctText } from '../graph';
  import { mcapText } from '../view';
  import { centerCandidates, missingKinds, PAIR_WINDOWS, relationsOf, type FlowPath } from './model';
  import { flowState } from './state.svelte';

  let {
    doc,
    path,
    window,
    onpeek,
    onopen,
  }: {
    doc: SectorGraphData;
    path: FlowPath;
    window: number;
    onpeek: (code: string) => void;
    onopen: (row: number) => void;
  } = $props();

  const cands = $derived(centerCandidates(doc, path, 10));
  const centerRow = $derived.by(() => {
    const code = flowState.relCenter;
    const i = code ? doc.rows.findIndex((r) => r.code === code) : -1;
    return i >= 0 ? i : (cands[0] ?? null);
  });
  const rel = $derived(centerRow !== null ? relationsOf(doc, centerRow, 8) : null);
  const missing = $derived(missingKinds(doc, ['SUPPLY_CHAIN', 'CUSTOMER']));
  const supply = $derived(missing.find((m) => m.kind === 'SUPPLY_CHAIN') ?? null);
  const customer = $derived(missing.find((m) => m.kind === 'CUSTOMER') ?? null);
  const wi = $derived(PAIR_WINDOWS.indexOf(window as 20 | 60));

  let box = $state<HTMLDivElement | undefined>(undefined);
  let W = $state(800);
  let H = $state(560);
  $effect(() => {
    if (!box) return;
    const ro = new ResizeObserver(() => {
      W = box?.clientWidth ?? 800;
      H = box?.clientHeight ?? 560;
    });
    ro.observe(box);
    return () => ro.disconnect();
  });
  const narrow = $derived(W < 560);

  interface RNode {
    row: number;
    code: string;
    name: string;
    x: number;
    y: number;
    r: number;
    role: 'center' | 'peer' | 'edge' | 'supplier' | 'customer';
    label: string;
  }

  const maxCap = $derived(Math.max(1, ...doc.rows.map((r) => r.mcap ?? 0)));
  function radius(mcap: number | null, center: boolean): number {
    if (center) return narrow ? 22 : 30;
    const max = narrow ? 13 : 20;
    if (mcap === null || mcap <= 0) return 6;
    return Math.max(6, Math.min(max, Math.sqrt(mcap / maxCap) * max * 2.2));
  }

  const nodes = $derived.by((): RNode[] => {
    if (!rel) return [];
    const c = doc.rows[rel.center];
    const cx = W * 0.5;
    const cy = H * 0.56;
    const out: RNode[] = [{ row: rel.center, code: c.code, name: c.name, x: cx, y: cy, r: radius(c.mcap, true), role: 'center', label: doc.fields[c.field]?.name ?? '' }];
    const n = rel.peers.length;
    rel.peers.forEach((i, k) => {
      const r = doc.rows[i];
      const t = n === 1 ? 0.5 : k / (n - 1);
      // 두 줄 지그재그 — 이름표가 서로 겹치지 않게(가운데에서 멀수록 아래로 살짝).
      const row2 = k % 2 === 1;
      out.push({ row: i, code: r.code, name: r.name, x: W * (narrow ? 0.12 + 0.76 * t : 0.27 + 0.46 * t), y: H * (row2 ? 0.31 : 0.13) + Math.abs(t - 0.5) * H * 0.04, r: radius(r.mcap, false), role: 'peer', label: '' });
    });
    const inMap = rel.edges.filter((e) => e.row !== null);
    inMap.forEach((e, k) => {
      const r = doc.rows[e.row as number];
      const t = inMap.length === 1 ? 0.5 : k / (inMap.length - 1);
      out.push({ row: e.row as number, code: r.code, name: r.name, x: W * (0.36 + 0.28 * t), y: H * 0.9, r: radius(r.mcap, false), role: 'edge', label: e.kind === 'SAME_ISSUER' ? '같은 발행사' : '연계 자산' });
    });
    // 공급사(왼쪽)·고객(오른쪽) — 서버 선(미장 제3자 언어모델 추출), 이 지도에 있는 상대만 원으로. 시총 큰 순 7개까지.
    for (const side of ['supplier', 'customer'] as const) {
      const list = rel.supply.filter((s) => s.side === side && s.row !== null).slice(0, 7);
      const top = Math.max(64, H * 0.3);
      const bot = H * 0.95;
      list.forEach((s, k) => {
        const r = doc.rows[s.row as number];
        if (out.some((o) => o.code === r.code)) return;
        const y = list.length === 1 ? (top + bot) / 2 : top + ((bot - top) * k) / (list.length - 1);
        const by = s.disclosedBy === 'both' ? '양쪽' : s.disclosedBy === 'center' ? '가운데 기업' : '상대';
        out.push({ row: s.row as number, code: r.code, name: r.name, x: W * (side === 'supplier' ? (narrow ? 0.1 : 0.12) : narrow ? 0.9 : 0.88), y, r: radius(r.mcap, false), role: side, label: `제3자 추출 · ${by} 공시` });
      });
    }
    return out;
  });
  const center = $derived(nodes[0] ?? null);
  const supplierCount = $derived(rel ? rel.supply.filter((s) => s.side === 'supplier').length : 0);
  const customerCount = $derived(rel ? rel.supply.filter((s) => s.side === 'customer').length : 0);
  const offMapSupply = $derived(rel ? rel.supply.filter((s) => s.row === null) : []);
  const outside = $derived(rel ? rel.edges.filter((e) => e.row === null) : []);

  let picked = $state<string | null>(null);
  const pickedNode = $derived(nodes.find((n) => n.code === picked) ?? null);

  function vs(row: number): number | null {
    return wi < 0 ? null : doc.rows[row].vs_field[wi];
  }
  const tone = (v: number | null) => (v === null ? 'none' : v > 0.0049 ? 'up' : v < -0.0049 ? 'down' : 'flat');

  function pick(n: RNode): void {
    picked = n.code;
    onpeek(n.code);
  }

  function recenter(code: string): void {
    flowState.relCenter = code;
    picked = null;
    onpeek(code);
  }

  /** 옆 열(공급사·고객) ↔ 가운데 — 가로로 나가는 곡선, 공급사 → 가운데 → 고객 방향. */
  function side(n: RNode, c: RNode): string {
    const fromLeft = n.x < c.x;
    const [p, q] = fromLeft ? [n, c] : [c, n];
    const x1 = p.x + p.r + 2;
    const x2 = q.x - q.r - 3;
    const mx = (x1 + x2) / 2;
    return `M${x1.toFixed(1)} ${p.y.toFixed(1)}C${mx.toFixed(1)} ${p.y.toFixed(1)} ${mx.toFixed(1)} ${q.y.toFixed(1)} ${x2.toFixed(1)} ${q.y.toFixed(1)}`;
  }

  function curve(a: RNode, b: RNode): string {
    const my = (a.y + b.y) / 2;
    return `M${a.x.toFixed(1)} ${(a.y + (b.y > a.y ? a.r : -a.r)).toFixed(1)}C${a.x.toFixed(1)} ${my.toFixed(1)} ${b.x.toFixed(1)} ${my.toFixed(1)} ${b.x.toFixed(1)} ${(b.y + (a.y > b.y ? b.r : -b.r)).toFixed(1)}`;
  }
</script>

<div class="rel">
  <div class="pick">
    <h3>시총 상위 <span>누르면 가운데에 놓는다</span></h3>
    {#each cands as i (doc.rows[i].code)}
      {@const r = doc.rows[i]}
      {@const v = vs(i)}
      <button type="button" aria-current={centerRow === i} onclick={() => recenter(r.code)}>
        <span class="n">{r.name}</span>
        <span class="v tnum tone-{tone(v)}">{pctText(v, '%p') ?? '—'}</span>
        <small>{mcapText(r.mcap, doc.mcap_unit) ?? '시총 없음'} · {doc.fields[r.field]?.name ?? ''}</small>
      </button>
    {/each}
  </div>

  <div class="main" bind:this={box}>
    {#if !rel || !center}
      <p class="empty">이 범위에는 종목이 없다.</p>
    {:else}
      <svg width={W} height={H} viewBox="0 0 {W} {H}" role="img" aria-label="{center.name} 관계">
        <g class="cols">
          <text x={W * (narrow ? 0.12 : 0.1)} y="16" class="ct">공급사 {supplierCount}</text>
          <text x={W * (narrow ? 0.88 : 0.9)} y="16" class="ct">고객 {customerCount}</text>
          {#if supplierCount || customerCount}<text x={W * 0.1} y="31" class="cs">점선 = 제3자 언어모델 추출</text><text x={W * 0.9} y="31" class="cs">(10-K · 표시 전용)</text>{/if}
          <text x={W * 0.5} y="16" class="ct">같은 분야 {rel.peersTotal}{rel.peersTotal > rel.peers.length ? ` 중 시총 상위 ${rel.peers.length}` : ''} · 값 = {window}세션 분야 대비</text>
          <text x={W * 0.5} y={H - 2} class="cs">같은 발행사·연계 자산 {rel.edges.length}</text>
        </g>
        {#each nodes.slice(1) as n (n.code)}
          <path class="edge" class:peer={n.role === 'peer'} class:third={n.role === 'supplier' || n.role === 'customer'} class:hot={picked === n.code} d={n.role === 'supplier' || n.role === 'customer' ? side(n, center) : curve(n, center)} />
        {/each}
        {#each nodes as n (n.code)}
          {@const v = vs(n.row)}
          <g class="node" class:sel={picked === n.code} class:center={n.role === 'center'} style:transform="translate({n.x}px, {n.y}px)" role="button" tabindex="0" onclick={() => pick(n)} onkeydown={(e) => e.key === 'Enter' && pick(n)}>
            <circle r={n.r + 4} class="ring" />
            <circle r={n.r} class="dot tone-{tone(v)}" />
            <text y={n.r + 15} class="nm">{n.name}</text>
            {#if !narrow || n.role === 'center'}
              <text y={n.r + 29} class="sub">{n.label ? `${n.label} · ` : ''}<tspan class="tone-t-{tone(v)}">{pctText(v, '%p') ?? '값 없음'}</tspan></text>
            {/if}
          </g>
        {/each}
      </svg>
      {#if supplierCount === 0}
        <div class="gapcol left">
          <p>공급사 없음</p>
          <small>{supply?.reason ?? '이 종목을 산다고 밝힌 공급 관계가 없음(제3자 추출 원천 기준)'}</small>
        </div>
      {/if}
      {#if customerCount === 0}
        <div class="gapcol right">
          <p>고객 없음</p>
          <small>{customer?.reason ?? '이 종목에 판다고 밝힌 고객 관계가 없음(제3자 추출 원천 기준)'}</small>
        </div>
      {/if}
      {#if pickedNode}
        <div class="card">
          <h4>{pickedNode.name} <span class="mono">{pickedNode.code}</span></h4>
          <p>
            {pickedNode.role === 'center' ? '가운데 기업' : pickedNode.role === 'supplier' ? `${doc.rows[centerRow ?? 0].name}의 공급사 · ${pickedNode.label}` : pickedNode.role === 'customer' ? `${doc.rows[centerRow ?? 0].name}의 고객 · ${pickedNode.label}` : pickedNode.label || '같은 분야'} · {doc.fields[doc.rows[pickedNode.row].field]?.name ?? ''} 대비 {window}세션
            <span class="tnum tone-t-{tone(vs(pickedNode.row))}">{pctText(vs(pickedNode.row), '%p') ?? '값 없음'}</span> · 시총 {mcapText(doc.rows[pickedNode.row].mcap, doc.mcap_unit) ?? '없음'}
          </p>
          <div class="acts">
            {#if pickedNode.role !== 'center'}<button type="button" class="pri" onclick={() => recenter(pickedNode.code)}>가운데에 놓기</button>{/if}
            <button type="button" onclick={() => onopen(pickedNode.row)}>흐름 지도에서 보기</button>
            <a href={router.href(analysisPath(doc.market, pickedNode.code))}>종목분석 →</a>
          </div>
        </div>
      {/if}
      {#if outside.length || offMapSupply.length}
        <p class="outside">이 지도 밖 연결: {[...outside.map((e) => `${e.other.market} ${e.other.name ?? e.other.code}(${e.kind === 'SAME_ISSUER' ? '같은 발행사' : '연계'})`), ...offMapSupply.slice(0, 6).map((s) => `${s.other.name ?? s.other.code}(${s.side === 'supplier' ? '공급사' : '고객'}·제3자 추출)`)].join(' · ')}{offMapSupply.length > 6 ? ` 외 ${offMapSupply.length - 6}` : ''}</p>
      {/if}
    {/if}
  </div>
</div>

<style>
  .rel {
    display: grid;
    grid-template-columns: 200px minmax(0, 1fr);
    gap: 18px;
    height: 100%;
    min-height: 0;
  }

  .pick {
    overflow-y: auto;
    min-height: 0;
  }

  .pick h3 {
    margin-bottom: 6px;
    font-size: var(--fs-13);
    font-weight: 650;
    color: var(--ink);
  }

  .pick h3 span {
    display: block;
    font-size: var(--fs-12);
    font-weight: 400;
    color: var(--ink3);
  }

  .pick button {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 0 8px;
    width: 100%;
    padding: 7px 6px;
    text-align: left;
    border-top: 1px solid var(--line);
    color: var(--ink);
    font-size: var(--fs-13);
  }

  .pick button:hover {
    background: var(--s1);
  }

  .pick button[aria-current='true'] {
    background: var(--accent-soft);
    font-weight: 650;
  }

  .pick .n {
    overflow-wrap: anywhere;
  }

  .pick .v {
    font-family: var(--f-mono);
    font-size: var(--fs-12);
  }

  .pick small {
    grid-column: 1 / -1;
    font-size: var(--fs-12);
    font-weight: 400;
    color: var(--ink3);
  }

  .main {
    position: relative;
    min-width: 0;
    min-height: 0;
    height: 100%;
    overflow: hidden;
  }

  svg {
    position: absolute;
    inset: 0;
    overflow: visible;
  }

  .ct {
    font-size: 12.5px;
    font-weight: 650;
    fill: var(--ink2);
    text-anchor: middle;
  }

  .cs {
    font-size: 12px;
    fill: var(--ink3);
    text-anchor: middle;
  }

  .edge {
    fill: none;
    stroke: var(--line2);
    stroke-width: 1.3;
  }

  .edge.third {
    stroke: var(--ink3);
    stroke-dasharray: 5 4;
  }

  .edge.peer {
    stroke-dasharray: 3 4;
  }

  .edge.hot {
    stroke: var(--ink2);
    stroke-width: 1.8;
  }

  .node {
    cursor: pointer;
    transition: transform 560ms var(--ease);
  }

  .node .ring {
    fill: none;
    stroke: var(--accent);
    stroke-width: 2;
    opacity: 0;
  }

  .node.sel .ring {
    opacity: 1;
  }

  .dot {
    stroke-width: 1.3;
  }

  .dot.tone-up {
    fill: color-mix(in srgb, var(--up) 30%, var(--bg));
    stroke: var(--up);
  }

  .dot.tone-down {
    fill: color-mix(in srgb, var(--down) 30%, var(--bg));
    stroke: var(--down);
  }

  .dot.tone-flat,
  .dot.tone-none {
    fill: color-mix(in srgb, var(--ink3) 25%, var(--bg));
    stroke: var(--ink3);
  }

  .node .nm {
    font-size: 13px;
    font-weight: 600;
    fill: var(--ink);
    text-anchor: middle;
    paint-order: stroke;
    stroke: var(--bg);
    stroke-width: 4px;
    stroke-linejoin: round;
  }

  .node.center .nm {
    font-size: 15px;
    font-weight: 700;
  }

  .node .sub {
    font-size: 11.5px;
    fill: var(--ink3);
    text-anchor: middle;
    paint-order: stroke;
    stroke: var(--bg);
    stroke-width: 4px;
    stroke-linejoin: round;
  }

  .tone-t-up {
    fill: var(--up);
    color: var(--up);
  }

  .tone-t-down {
    fill: var(--down);
    color: var(--down);
  }

  .tone-t-flat,
  .tone-t-none {
    fill: var(--ink3);
    color: var(--ink3);
  }

  .gapcol {
    position: absolute;
    top: 34%;
    width: 22%;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .gapcol p {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .gapcol.left {
    left: 0;
  }

  .gapcol.right {
    right: 0;
    text-align: right;
  }

  .card {
    position: absolute;
    left: 0;
    bottom: 0;
    max-width: 360px;
    padding: 12px 14px;
    background: var(--s1);
    border: 1px solid var(--line2);
    border-radius: var(--r-overlay);
    box-shadow: var(--shadow-overlay);
    font-size: var(--fs-13);
  }

  .card h4 {
    margin: 0 0 4px;
    font-size: var(--fs-15);
    color: var(--ink);
  }

  .card p {
    margin: 0 0 8px;
    color: var(--ink2);
  }

  .acts {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .acts button,
  .acts a {
    padding: 4px 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .acts .pri {
    background: var(--ink);
    color: var(--bg);
    border-color: var(--ink);
  }

  .outside {
    position: absolute;
    right: 0;
    bottom: 0;
    max-width: 50%;
    font-size: var(--fs-12);
    color: var(--ink3);
    text-align: right;
  }

  .empty {
    padding: 40px 0;
    color: var(--ink3);
  }

  .mono {
    font-family: var(--f-mono);
    font-size: 0.9em;
    color: var(--ink3);
    font-weight: 400;
  }

  @media (max-width: 760px) {
    .rel {
      grid-template-columns: 1fr;
      grid-template-rows: auto minmax(0, 1fr);
    }

    .pick {
      display: flex;
      gap: 6px;
      overflow-x: auto;
    }

    .pick h3,
    .pick small,
    .pick .v {
      display: none;
    }

    .pick button {
      flex: none;
      width: auto;
      border: 1px solid var(--line);
      border-radius: 16px;
      padding: 4px 10px;
    }

    .gapcol {
      display: none;
    }
  }
</style>
