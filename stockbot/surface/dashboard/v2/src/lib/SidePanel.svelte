<script lang="ts">
  import { animate } from 'motion';
  import type { MapLayout } from './layout';
  import type { BadgeState, MapNode, MarketMapAsof } from './types';
  import { fmtAsof, fmtInt, fmtMcap, MISSING_LABEL } from './format';

  interface Props {
    layout: MapLayout;
    node: MapNode | null;
    nodeIndex: number | null;
    badges: BadgeState;
    asof: MarketMapAsof;
    reduceMotion: boolean;
    onclose: () => void;
    onzoom: () => void;
  }

  let { layout, node, nodeIndex, badges, asof, reduceMotion, onclose, onzoom }: Props = $props();

  let el: HTMLElement | undefined = $state();

  const open = $derived(node !== null);
  const sector = $derived(
    nodeIndex === null ? null : (layout.sectors[layout.sectorOf[nodeIndex]] ?? null),
  );
  const badgeList = $derived.by(() => {
    if (!node) return [] as { key: string; label: string }[];
    if (badges.status !== 'ok') return [];
    const sym = node.symbol.toUpperCase();
    const out: { key: string; label: string }[] = [];
    if (badges.sets.candidates.has(sym)) out.push({ key: 'cand', label: '후보' });
    if (badges.sets.watchlist.has(sym)) out.push({ key: 'watch', label: '워치' });
    if (badges.sets.positions.has(sym)) out.push({ key: 'pos', label: '보유' });
    return out;
  });

  $effect(() => {
    const target = open ? 0 : 400;
    const node_ = el;
    if (!node_) return;
    if (reduceMotion) {
      node_.style.transform = `translateX(${target}px)`;
      node_.style.opacity = open ? '1' : '0';
      return;
    }
    const controls = animate(
      node_,
      { x: target, opacity: open ? 1 : 0 },
      { type: 'spring', stiffness: 300, damping: 30 },
    );
    return () => controls.stop();
  });
</script>

<aside
  class="panel glass"
  class:open
  bind:this={el}
  aria-hidden={!open}
  aria-label="선택 종목 상세"
>
  {#if node}
    <div class="head">
      <div class="title">
        <h2>{node.name}</h2>
        <span class="sym">{node.symbol}</span>
      </div>
      <button type="button" class="x" onclick={onclose} aria-label="닫기">✕</button>
    </div>

    <div class="badges">
      {#if badges.status === 'ok'}
        {#if badgeList.length === 0}
          <span class="badge none">운영 표면 등록 없음</span>
        {:else}
          {#each badgeList as b (b.key)}
            <span class="badge {b.key}">{b.label}</span>
          {/each}
        {/if}
      {:else if badges.status === 'loading'}
        <span class="badge none">상태 조회 중…</span>
      {:else}
        <span class="badge err" title={badges.reason}>상태 미확인</span>
      {/if}
    </div>

    <dl class="fields">
      <div><dt>시장</dt><dd>{node.market} <span class="dim">({node.analysis_market})</span></dd></div>
      <div>
        <dt>섹터</dt>
        <dd>
          {#if sector}
            <span class="swatch" style:background="rgb({sector.rgb.join(' ')})"></span>
            {sector.name}
            <span class="dim">{sector.id}</span>
          {:else}
            {MISSING_LABEL}
          {/if}
        </dd>
      </div>
      <div>
        <dt>시가총액</dt>
        <dd class:missing={node.mcap_quality === 'MISSING'}>{fmtMcap(node.mcap_100m)}</dd>
      </div>
      <div>
        <dt>데이터 품질</dt>
        <dd>
          <span class="q {node.sector_quality.toLowerCase()}">섹터 {node.sector_quality}</span>
          <span class="q {node.mcap_quality.toLowerCase()}">시총 {node.mcap_quality}</span>
        </dd>
      </div>
      {#if sector}
        <div>
          <dt>섹터 규모</dt>
          <dd>
            종목 {fmtInt(sector.count)} · 합산 시총 {fmtMcap(sector.mcap100m)}
            {#if sector.mcapKnown < sector.count}
              <span class="dim">(시총 수집 {fmtInt(sector.mcapKnown)}/{fmtInt(sector.count)})</span>
            {/if}
          </dd>
        </div>
      {/if}
    </dl>

    <div class="actions">
      <button type="button" onclick={onzoom}>이 종목으로 확대</button>
    </div>

    <p class="asof">
      as-of · KR 분류 {fmtAsof(asof.kr_sector)} · KR 시총 {fmtAsof(asof.kr_value)} · US 유니버스
      {fmtAsof(asof.us_universe)}
    </p>
    {#if node.analysis_market === 'US'}
      <p class="note">미장은 아직 섹터·시총을 수집하지 않는다. 거래소 묶음만 표시된다.</p>
    {/if}
  {/if}
</aside>

<style>
  .panel {
    position: absolute;
    top: 12px;
    right: 12px;
    bottom: 12px;
    width: 360px;
    max-width: calc(100vw - 24px);
    z-index: 32;
    border-radius: 16px;
    padding: 16px 18px;
    overflow-y: auto;
    transform: translateX(400px);
    opacity: 0;
    pointer-events: none;
  }
  .panel.open {
    pointer-events: auto;
  }

  .head {
    display: flex;
    align-items: flex-start;
    gap: 12px;
  }
  .title {
    min-width: 0;
  }
  h2 {
    margin: 0;
    font-size: 19px;
    font-weight: 620;
    letter-spacing: -0.015em;
    color: var(--text-0);
    line-height: 1.25;
    overflow-wrap: anywhere;
  }
  .sym {
    font-size: 12px;
    color: var(--text-3);
    font-variant-numeric: tabular-nums;
  }
  .x {
    margin-left: auto;
    flex: 0 0 auto;
    font: inherit;
    font-size: 12px;
    color: var(--text-2);
    background: rgba(255, 255, 255, 0.05);
    border: 1px solid var(--line-1);
    border-radius: 8px;
    width: 26px;
    height: 26px;
    cursor: pointer;
  }
  .x:hover {
    background: rgba(255, 255, 255, 0.11);
  }

  .badges {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 12px 0 4px;
  }
  .badge {
    font-size: 11px;
    padding: 3px 9px;
    border-radius: 999px;
    border: 1px solid var(--line-1);
    color: var(--text-2);
    background: rgba(255, 255, 255, 0.04);
  }
  .badge.cand {
    color: var(--accent);
    border-color: color-mix(in srgb, var(--accent) 45%, transparent);
    background: color-mix(in srgb, var(--accent) 14%, transparent);
  }
  .badge.watch {
    color: var(--amber);
    border-color: color-mix(in srgb, var(--amber) 45%, transparent);
    background: color-mix(in srgb, var(--amber) 13%, transparent);
  }
  .badge.pos {
    color: var(--green);
    border-color: color-mix(in srgb, var(--green) 45%, transparent);
    background: color-mix(in srgb, var(--green) 13%, transparent);
  }
  .badge.err {
    color: var(--red);
    border-color: color-mix(in srgb, var(--red) 45%, transparent);
  }

  .fields {
    margin: 14px 0 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }
  .fields > div {
    display: grid;
    grid-template-columns: 82px 1fr;
    gap: 10px;
    padding: 8px 0;
    border-top: 1px solid var(--line-0);
    align-items: baseline;
  }
  dt {
    font-size: 11.5px;
    color: var(--text-3);
  }
  dd {
    margin: 0;
    font-size: 13px;
    color: var(--text-0);
    overflow-wrap: anywhere;
  }
  dd.missing {
    color: var(--text-3);
    font-style: italic;
  }
  .dim {
    color: var(--text-3);
    font-size: 11px;
  }
  .swatch {
    display: inline-block;
    width: 9px;
    height: 9px;
    border-radius: 2px;
    vertical-align: baseline;
  }
  .q {
    display: inline-block;
    font-size: 10.5px;
    padding: 2px 7px;
    border-radius: 6px;
    margin-right: 5px;
    font-variant-numeric: tabular-nums;
  }
  .q.healthy {
    color: var(--green);
    background: color-mix(in srgb, var(--green) 12%, transparent);
  }
  .q.missing {
    color: var(--amber);
    background: color-mix(in srgb, var(--amber) 12%, transparent);
  }

  .actions {
    margin-top: 14px;
  }
  .actions button {
    font: inherit;
    font-size: 12.5px;
    color: var(--text-0);
    background: rgba(255, 255, 255, 0.06);
    border: 1px solid var(--line-1);
    border-radius: 10px;
    padding: 7px 13px;
    cursor: pointer;
    width: 100%;
  }
  .actions button:hover {
    background: rgba(255, 255, 255, 0.12);
  }

  .asof,
  .note {
    margin: 14px 0 0;
    font-size: 11px;
    color: var(--text-3);
    line-height: 1.6;
  }
  .note {
    color: var(--amber);
  }
</style>
