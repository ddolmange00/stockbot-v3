<script lang="ts">
  /**
   * 로테이션 히트맵(DESK-1018 §3.6 · C9′ `ui.sector_rotation.v1`) — 시장 지도 › 흐름의 표시 전환 [회전 산점도 · 일별 히트맵 · 분기 펀드]
   * 중 일별 히트맵(섹터 · 분야 단계만 — 종목 행은 없다, 2026-10-21 흐름·회전 탭 합침).
   * 행 = 섹터(누르면 그 섹터의 분야가 펼쳐짐), 열 = 최근 세션(머리 [일별 · 5세션 묶음]), 칸 = 그 세션 시장 대비 %p — 한국 관례 빨강 위 · 파랑 아래,
   * 0 근처 무채색의 연속 발산 색. 행 끝 = 5·20세션 누적 %p 와 순위 변화 화살표. 정렬 · 순위 · 값은 전부 서버 — 화면은 색 세기(표시 변환)와 배치만.
   * 빈 칸은 회색 + 서버 사유(0 으로 칠하지 않음). 요청 때 읽음(`requestJson`, 시장·자료가 바뀌면 다시).
   */
  import { untrack, type Snippet } from 'svelte';
  import { fetchSectorRotation, cellReason, type RotationRow, type SectorRotationEnvelope } from '../../../data/sectorRotation';
  import type { AtlasMarket } from '../../../data/atlas';
  import { tip } from '../../../shell/tooltip.svelte';
  import Segmented from '../../../widgets/Segmented.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import Blank from '../../../widgets/state/Blank.svelte';
  import { intensity } from '../treemap/treemap';

  let {
    market,
    focus = null,
    controls,
  }: {
    market: AtlasMarket;
    /** 흐름 지도에서 들어와 있던 섹터 id — 그 섹터의 분야를 펼친 채로 연다(섹터 · 분야 단계). */
    focus?: string | null;
    controls?: Snippet;
  } = $props();

  /** 색 포화 — 일별 칸 ±2%p, 5세션 묶음 ±5%p(표시 눈금 — 판정 아님). */
  const CAP_DAY = 2;
  const CAP_BLOCK = 5;

  let mode = $state<'day' | 'block'>('day');
  let open = $state<Set<string>>(new Set(untrack(() => (focus ? [focus] : []))));
  let env = $state.raw<SectorRotationEnvelope | null>(null);
  let error = $state<string | null>(null);
  let seq = 0;

  $effect(() => {
    const m = market;
    const mine = ++seq;
    error = null;
    void fetchSectorRotation(m).then((got) => {
      if (mine !== seq) return;
      if (got.ok) env = got.value;
      else error = `${got.error.message}${got.error.status ? ` (HTTP ${got.error.status})` : ''}`;
    });
  });

  const d = $derived(env !== null && env.data.market === market ? env.data : null);
  const cols = $derived(d ? (mode === 'day' ? d.axis.length : (d.rows[0]?.blocks.length ?? 0)) : 0);
  const blockHeads = $derived(d?.rows[0]?.blocks ?? []);

  function toggle(id: string) {
    const next = new Set(open);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    open = next;
  }

  function signed(v: number, unit: string): string {
    return `${v > 0 ? '+' : ''}${v.toFixed(2)}${unit}`;
  }

  /** 칸 배경 — 세기 k(−1…1)를 상승/하락 토큰과 바탕색 사이 섞음으로(표시 변환만). */
  function fill(v: number | null, cap: number): string | null {
    const k = intensity(v, cap);
    if (k === null) return null;
    const pct = Math.round(Math.abs(k) * 78);
    return `color-mix(in oklab, var(${k >= 0 ? '--up' : '--down'}) ${pct}%, var(--bg))`;
  }

  function strong(v: number | null, cap: number): boolean {
    const k = intensity(v, cap);
    return k !== null && Math.abs(k) > 0.55;
  }

  function dayTip(r: RotationRow, i: number): string {
    const v = r.cells[i];
    const dt = d?.axis[i] ?? '';
    if (v === null) return `${r.name} · ${dt} — ${cellReason(r, i) ?? '사유 없음'}`;
    const own = r.ret[i];
    const mk = d?.market_ret[i] ?? null;
    return `${r.name} · ${dt} · 시장 대비 ${signed(v, '%p')}${own !== null ? ` · 묶음 ${signed(own, '%')}` : ''}${mk !== null ? ` · 시장 ${signed(mk, '%')}` : ''}`;
  }

  function blockTip(r: RotationRow, j: number): string {
    const b = r.blocks[j];
    if (!b) return r.name;
    return b.excess_pp === null ? `${r.name} · ${b.from} ~ ${b.to} — ${b.excess_pp_blank_reason ?? '사유 없음'}` : `${r.name} · ${b.from} ~ ${b.to} · 시장 대비 ${signed(b.excess_pp, '%p')}`;
  }

  function arrow(change: number | null): { glyph: string; cls: string } {
    if (change === null) return { glyph: '·', cls: 'flat' };
    if (change > 0) return { glyph: `▲${change}`, cls: 'up' };
    if (change < 0) return { glyph: `▼${-change}`, cls: 'down' };
    return { glyph: '=', cls: 'flat' };
  }

  function rankTip(r: RotationRow, h: 5 | 20): string {
    const now = h === 5 ? r.rank_5 : r.rank_20;
    const before = h === 5 ? r.rank_5_before : r.rank_20_before;
    const cum = h === 5 ? r.cum_5_pp : r.cum_20_pp;
    const why = r.reasons[h === 5 ? 'rank_change_5' : 'rank_change_20'] ?? r.reasons[h === 5 ? 'cum_5_pp' : 'cum_20_pp'];
    if (now === null || before === null) return `${h}세션 순위 변화 없음 — ${why ?? '사유 없음'}`;
    return `${h}세션 누적 ${cum === null ? '—' : signed(cum, '%p')} · 순위 ${before} → ${now}(${h}세션 전 창 → 지금)`;
  }

  /** 순위 오름·내림 상위 3 — 서버 5세션 순위 변화(rank_change_5) 그대로 정렬만(섹터 행만). */
  const movers = $derived.by(() => {
    const rows = (d?.rows ?? []).filter((r) => r.kind === 'SECTOR' && r.rank_change_5 !== null);
    const up = rows.filter((r) => (r.rank_change_5 ?? 0) > 0).sort((a, b) => (b.rank_change_5 ?? 0) - (a.rank_change_5 ?? 0)).slice(0, 3);
    const down = rows.filter((r) => (r.rank_change_5 ?? 0) < 0).sort((a, b) => (a.rank_change_5 ?? 0) - (b.rank_change_5 ?? 0)).slice(0, 3);
    return { up, down };
  });
  const LEGEND = [-1, -0.66, -0.33, 0, 0.33, 0.66, 1];
  const capOf = (m: 'day' | 'block') => (m === 'day' ? CAP_DAY : CAP_BLOCK);
  const MOVER_GROUPS = [
    { t: '순위 오름', key: 'up' as const, cls: 'up', none: '5세션 순위가 오른 섹터 없음' },
    { t: '순위 내림', key: 'down' as const, cls: 'down', none: '5세션 순위가 내린 섹터 없음' },
  ];

  /** 요약 한 줄 — 서버 순서(20세션 순위)의 맨 위·맨 아래 행을 그대로(화면이 다시 고르지 않음). */
  const summary = $derived.by(() => {
    if (!d || d.rows.length === 0) return null;
    const top = d.rows[0];
    const bottom = d.rows[d.rows.length - 1];
    if (top.rank_20 === null) return null;
    const cum = (r: RotationRow) => (r.cum_20_pp !== null ? ` ${signed(r.cum_20_pp, '%p')}` : '');
    return bottom.rank_20 !== null && bottom !== top ? `20세션 1위 ${top.name}${cum(top)} · ${bottom.rank_20}위 ${bottom.name}${cum(bottom)}` : `20세션 1위 ${top.name}${cum(top)}`;
  });
</script>

{#snippet line(r: RotationRow, depth: number)}
  {@const a5 = arrow(r.rank_change_5)}
  {@const a20 = arrow(r.rank_change_20)}
  <div class="row" class:field={depth > 0} role="row">
    <span class="name" role="rowheader">
      {#if r.kind === 'SECTOR' && r.fields.length}
        <button type="button" class="exp" aria-expanded={open.has(r.id)} onclick={() => toggle(r.id)}>{open.has(r.id) ? '−' : '+'}</button>
      {:else}
        <span class="exp ph" aria-hidden="true"></span>
      {/if}
      <span class="nm">{r.name}</span><span class="mb tnum">{r.members}</span>
    </span>
    {#if mode === 'day'}
      {#each r.cells as v, i (i)}
        {@const bg = fill(v, CAP_DAY)}
        <span class="cell tnum" class:none={v === null} class:ink={strong(v, CAP_DAY)} style:background={bg} role="cell" use:tip={dayTip(r, i)} aria-label={dayTip(r, i)}>{v === null ? '' : v.toFixed(1)}</span>
      {/each}
    {:else}
      {#each r.blocks as b, j (b.from)}
        {@const bg = fill(b.excess_pp, CAP_BLOCK)}
        <span class="cell blk tnum" class:none={b.excess_pp === null} class:ink={strong(b.excess_pp, CAP_BLOCK)} style:background={bg} role="cell" use:tip={blockTip(r, j)}>{b.excess_pp === null ? '' : signed(b.excess_pp, '')}</span>
      {/each}
    {/if}
    <span class="end tnum" role="cell" use:tip={rankTip(r, 5)}>{r.cum_5_pp === null ? '' : signed(r.cum_5_pp, '')}<span class="ar {a5.cls}">{a5.glyph}</span></span>
    <span class="end tnum" role="cell" use:tip={rankTip(r, 20)}>{r.cum_20_pp === null ? '' : signed(r.cum_20_pp, '')}<span class="ar {a20.cls}">{a20.glyph}</span></span>
  </div>
  {#if r.kind === 'SECTOR' && open.has(r.id)}
    {#each r.fields as f (f.id)}{@render line(f, depth + 1)}{/each}
  {/if}
{/snippet}

<div class="rh">
  <p class="sum"><span class="lamp" aria-hidden="true"></span>{market === 'KR' ? '국장' : '미장'} 로테이션{#if d && summary} · {summary}{:else if d} · {d.blank_reason ?? '순위 없음'}{/if}</p>
  <div class="bar">
    {@render controls?.()}
    <!-- 이름표 + 단추 한 덩어리(넓은 화면 = display: contents 라 배치 그대로, 폰 = 같이 줄을 바꾼다). -->
    <span class="grp">
      <span class="lb">열</span>
      <Segmented label="열" options={[{ id: 'day', label: '일별' }, { id: 'block', label: '5세션 묶음' }]} value={mode} onchange={(id) => (mode = id as 'day' | 'block')} />
    </span>
    {#if d}
      <span class="note end-note">기준 {d.benchmark.name ?? d.benchmark.instrument_id ?? '기준 지수 없음'} · {d.as_of ?? '날짜 없음'}까지 {d.axis.length}세션 · 가중 {d.weight_basis.rule === 'PIT_CAP' ? '그날 시총' : '지금 시총(표시 전용)'}</span>
    {/if}
  </div>

  {#if d === null}
    {#if error}<p class="note">로테이션 히트맵을 받지 못함 — {error}</p>{:else}<SkLines lines={8} />{/if}
  {:else if d.status === 'NOT_READY' || d.rows.length === 0}
    <Blank reason={d.blank_reason} />
  {:else}
    <div class="scroll">
      <div class="grid" role="table" aria-label="섹터 로테이션 — 시장 대비 %p" style:--cols={cols}>
        <div class="row head" role="row">
          <span class="name" role="columnheader">섹터 · 분야 <span class="dim">(종목 수)</span></span>
          {#if mode === 'day'}
            {#each d.axis as dt, i (dt)}
              <span class="hd tnum" role="columnheader" title={dt}>{i === 0 || dt.slice(5, 7) !== d.axis[i - 1].slice(5, 7) ? `${Number(dt.slice(5, 7))}/${Number(dt.slice(8, 10))}` : Number(dt.slice(8, 10))}</span>
            {/each}
          {:else}
            {#each blockHeads as b (b.from)}
              <span class="hd blk tnum" role="columnheader">{Number(b.from.slice(5, 7))}/{Number(b.from.slice(8, 10))}~</span>
            {/each}
          {/if}
          <span class="end hd" role="columnheader" use:tip={'5세션 누적 시장 대비 %p · 화살표 = 5세션 전 창 대비 순위 변화'}>5세션</span>
          <span class="end hd" role="columnheader" use:tip={'20세션 누적 시장 대비 %p · 화살표 = 20세션 전 창 대비 순위 변화 · 정렬 기준'}>20세션</span>
        </div>
        {#each d.rows as r (r.id)}{@render line(r, 0)}{/each}
      </div>
    </div>
    <div class="legend">
      <span class="m">−{capOf(mode)}%p</span>
      {#each LEGEND as k (k)}<i style:background={fill(k * capOf(mode), capOf(mode)) ?? 'var(--s1)'}></i>{/each}
      <span class="m">+{capOf(mode)}%p</span>
      <span class="hatch" aria-hidden="true"></span><span>값 없음</span>
    </div>
    <div class="cols">
      {#each MOVER_GROUPS as g (g.key)}
        {@const rows = movers[g.key]}
        <section aria-label={g.t}>
          <h2 class="h2">{g.t} <span class="dim">5세션</span></h2>
          {#if rows.length === 0}<p class="note">{g.none}</p>{/if}
          <table class="t">
            <tbody>
              {#each rows as r (r.id)}
                <tr use:tip={rankTip(r, 5)}><td>{r.name}</td><td class="r tnum {g.cls}">{arrow(r.rank_change_5).glyph}</td><td class="r tnum">{r.cum_5_pp === null ? '' : signed(r.cum_5_pp, '%p')}</td><td class="r tnum dim">{r.rank_5_before ?? '?'} → {r.rank_5 ?? '?'}위</td></tr>
              {/each}
            </tbody>
          </table>
        </section>
      {/each}
    </div>
    <p class="note" use:tip={d.rule}>
      칸 = 그 세션 묶음 수익률 − 시장 수익률(%p) · 정렬 = 20세션 순위(서버){#if d.unplaced.fields} · 선언 섹터가 없는 분야 {d.unplaced.fields}개(종목 {d.unplaced.members})는 행에 없음{/if}{#if d.weight_basis.note} · {d.weight_basis.note}{/if}
    </p>
  {/if}
</div>

<style>
  .rh {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
  }
  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 16px;
  }
  .sum {
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 0;
    padding: 11px 0;
    border-bottom: 1px solid var(--line);
    font-size: 15px;
    font-weight: 500;
  }
  .lamp {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--pt);
  }
  .grp {
    display: contents;
  }
  .lb {
    font-size: 12px;
    color: var(--ink3);
    margin-right: -10px;
  }
  .end-note {
    margin-left: auto;
    font-family: var(--f-mono);
  }
  .m {
    font-family: var(--f-mono);
  }
  .legend {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px;
    font-size: 12px;
    color: var(--ink3);
  }
  .legend i {
    display: block;
    width: 26px;
    height: 10px;
  }
  .legend .m:first-child {
    margin-right: 4px;
  }
  .hatch {
    width: 12px;
    height: 10px;
    margin: 0 4px 0 16px;
    background: repeating-linear-gradient(135deg, var(--s1) 0 3px, var(--s2) 3px 6px);
  }
  .cols {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(300px, 1fr));
    gap: 0 32px;
    padding-top: 8px;
  }
  .h2 {
    margin: 0 0 6px;
    font-size: 13px;
    font-weight: 600;
  }
  .t {
    width: 100%;
    border-collapse: collapse;
    font-size: 13px;
  }
  .t td {
    padding: 5px 8px 5px 0;
    border-bottom: 1px solid var(--line);
    white-space: nowrap;
  }
  .t .r {
    text-align: right;
  }
  .t .up {
    color: var(--up);
  }
  .t .down {
    color: var(--down);
  }
  .note,
  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }
  .summary {
    font-size: var(--fs-13);
    color: var(--ink);
  }
  .scroll {
    overflow-x: auto;
    min-width: 0;
  }
  .grid {
    display: grid;
    gap: 1px;
    min-width: max-content;
    background: var(--bg);
  }
  .row {
    display: grid;
    grid-template-columns: minmax(150px, 190px) repeat(var(--cols), minmax(34px, 1fr)) 84px 84px;
    gap: 1px;
    align-items: stretch;
  }
  .row.head {
    position: sticky;
    top: 0;
    background: var(--bg);
  }
  .name {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 2px 6px;
    font-size: var(--fs-13);
    color: var(--ink);
    overflow-wrap: anywhere;
  }
  .row.field .name {
    padding-left: 26px;
    color: var(--ink2);
    font-size: var(--fs-12);
  }
  .exp {
    flex: none;
    width: 16px;
    height: 16px;
    line-height: 14px;
    text-align: center;
    border: 1px solid var(--line2);
    border-radius: 2px;
    color: var(--ink2);
    font-size: 12px;
  }
  .exp.ph {
    border-color: transparent;
  }
  .mb {
    margin-left: auto;
    font-size: var(--fs-12);
    color: var(--ink3);
  }
  .cell {
    min-height: 30px;
    display: grid;
    place-items: center;
    font-family: var(--f-mono);
    font-size: var(--fs-12);
    color: var(--ink);
    background: var(--s1);
    overflow: hidden;
    outline: 1px solid transparent;
    outline-offset: -1px;
    transition: outline-color var(--dur-hover, 120ms);
  }
  .cell:hover {
    outline-color: var(--ink);
  }
  .cell.ink {
    color: #fff;
  }
  .cell.none {
    background: repeating-linear-gradient(135deg, var(--s1) 0 3px, var(--s2) 3px 6px);
  }
  .cell.blk {
    display: grid;
    place-items: center;
    font-size: var(--fs-12);
    color: var(--ink);
  }
  .cell.blk.ink {
    color: #fff;
  }
  .hd {
    font-size: var(--fs-12);
    color: var(--ink3);
    text-align: center;
    padding: 2px 0;
  }
  .end {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 4px;
    padding: 0 6px;
    font-size: var(--fs-12);
    color: var(--ink2);
  }
  .end.hd {
    justify-content: flex-end;
  }
  .ar {
    min-width: 26px;
    text-align: right;
    font-size: var(--fs-12);
  }
  .ar.up {
    color: var(--up);
  }
  .ar.down {
    color: var(--down);
  }
  .ar.flat {
    color: var(--ink3);
  }

  /*
   * 폰(2026-10-26 폰 문법): 옆으로 밀어도 섹터 · 분야 이름 칸이 왼쪽에 붙어 있다(어느 행인지 잃지 않게) · 칸 · 머리 · 화살표 글자 13px 이상 ·
   * 펼침 단추 누름 자리 44px · 이름표 + 단추 한 덩어리.
   */
  @media (max-width: 760px) {
    .rh {
      --fs-12: var(--fs-aux);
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
    .end-note {
      margin-left: 0;
    }
    .row {
      grid-template-columns: minmax(118px, 132px) repeat(var(--cols), minmax(40px, 1fr)) 76px 76px;
    }
    .name {
      position: sticky;
      left: 0;
      z-index: 1;
      background: var(--bg);
      box-shadow: 1px 0 0 var(--line);
    }
    .row.head {
      z-index: 2;
    }
    .cell {
      min-height: 40px;
      font-size: var(--fs-aux);
    }
    .hd,
    .ar {
      font-size: var(--fs-aux);
    }
    .exp {
      position: relative;
      width: 24px;
      height: 24px;
      line-height: 22px;
      font-size: var(--fs-14);
    }
    .exp::after {
      content: '';
      position: absolute;
      inset: -10px;
    }
    .legend {
      font-size: var(--fs-aux);
    }
  }
</style>
