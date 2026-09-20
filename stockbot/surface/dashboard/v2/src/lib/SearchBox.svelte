<script lang="ts">
  import type { MapLayout } from './layout';
  import { groupHits, type SearchResult } from './search';
  import type { MapNode } from './types';
  import { fmtInt, fmtMcap } from './format';

  interface Props {
    layout: MapLayout;
    nodes: MapNode[];
    result: SearchResult;
    value: string;
    oninput: (v: string) => void;
    onpick: (index: number) => void;
  }

  let { layout, nodes, result, value, oninput, onpick }: Props = $props();

  let open = $state(false);
  const groups = $derived(result.matched === null ? [] : groupHits(layout, result.hits));
</script>

<div class="wrap">
  <div class="field glass">
    <svg viewBox="0 0 16 16" aria-hidden="true"><circle cx="7" cy="7" r="4.6" /><line x1="10.4" y1="10.4" x2="14" y2="14" /></svg>
    <input
      type="search"
      placeholder="종목·섹터 검색 (띄어쓰기 = 합집합, 예: 해양 우주)"
      autocomplete="off"
      spellcheck="false"
      {value}
      oninput={(e) => {
        open = true;
        oninput((e.currentTarget as HTMLInputElement).value);
      }}
      onfocus={() => (open = true)}
      onkeydown={(e) => {
        if (e.key === 'Escape') {
          open = false;
          (e.currentTarget as HTMLInputElement).blur();
        }
      }}
    />
    {#if result.matched !== null}
      <span class="count">{fmtInt(result.total)}건</span>
    {/if}
  </div>

  {#if open && result.matched !== null}
    <div class="results glass">
      {#if result.hits.length === 0}
        <p class="empty">일치 없음 — 토큰: {result.tokens.join(' · ')}</p>
      {:else}
        {#if result.total > result.hits.length}
          <p class="more">시총 상위 {result.hits.length}건 표시 (전체 {fmtInt(result.total)}건은 지도에서 강조)</p>
        {/if}
        {#each groups as g (g.sectorIndex)}
          <div class="group">
            <div class="ghead">
              <span class="swatch" style:background="rgb({layout.sectors[g.sectorIndex].rgb.join(' ')})"></span>
              {g.sectorName}
              <span class="gcount">{g.items.length}</span>
            </div>
            {#each g.items as hit (hit.index)}
              <button
                type="button"
                class="row"
                onclick={() => {
                  open = false;
                  onpick(hit.index);
                }}
              >
                <span class="nm">{nodes[hit.index].name}</span>
                <span class="sym">{nodes[hit.index].symbol}</span>
                <span class="mc">{fmtMcap(nodes[hit.index].mcap_100m)}</span>
              </button>
            {/each}
          </div>
        {/each}
      {/if}
    </div>
  {/if}
</div>

<style>
  .wrap {
    position: absolute;
    top: 64px;
    left: 12px;
    z-index: 28;
    width: 372px;
    max-width: calc(100vw - 24px);
    pointer-events: auto;
  }

  .field {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 8px 12px;
    border-radius: 12px;
  }
  .field svg {
    width: 15px;
    height: 15px;
    flex: 0 0 auto;
    fill: none;
    stroke: var(--text-3);
    stroke-width: 1.5;
    stroke-linecap: round;
  }
  input {
    flex: 1 1 auto;
    min-width: 0;
    font: inherit;
    font-size: 13px;
    color: var(--text-0);
    background: none;
    border: 0;
    outline: none;
  }
  input::placeholder {
    color: var(--text-3);
  }
  input::-webkit-search-cancel-button {
    filter: invert(1) opacity(0.45);
  }
  .count {
    font-size: 11.5px;
    color: var(--accent);
    font-variant-numeric: tabular-nums;
    flex: 0 0 auto;
  }

  .results {
    margin-top: 8px;
    border-radius: 12px;
    max-height: min(56vh, 520px);
    overflow-y: auto;
    padding: 6px;
  }
  .empty,
  .more {
    margin: 6px 8px;
    font-size: 11.5px;
    color: var(--text-3);
  }

  .group + .group {
    margin-top: 4px;
  }
  .ghead {
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 6px 8px 4px;
    font-size: 11px;
    color: var(--text-2);
    letter-spacing: 0.01em;
    position: sticky;
    top: 0;
    background: linear-gradient(to bottom, rgba(14, 17, 24, 0.94), rgba(14, 17, 24, 0.78));
    backdrop-filter: blur(6px);
  }
  .swatch {
    width: 8px;
    height: 8px;
    border-radius: 2px;
    flex: 0 0 auto;
  }
  .gcount {
    margin-left: auto;
    color: var(--text-3);
    font-variant-numeric: tabular-nums;
  }

  .row {
    display: flex;
    align-items: baseline;
    gap: 8px;
    width: 100%;
    text-align: left;
    font: inherit;
    font-size: 12.5px;
    color: var(--text-1);
    background: none;
    border: 0;
    border-radius: 8px;
    padding: 5px 8px;
    cursor: pointer;
  }
  .row:hover {
    background: rgba(255, 255, 255, 0.07);
  }
  .row:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
  .nm {
    color: var(--text-0);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .sym {
    color: var(--text-3);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
  }
  .mc {
    margin-left: auto;
    color: var(--text-2);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    flex: 0 0 auto;
  }
</style>
