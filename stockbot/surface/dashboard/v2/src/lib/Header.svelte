<script lang="ts">
  import { fmtAsof, fmtInt, fmtMs } from './format';
  import type { MarketMap } from './types';

  interface Props {
    map: MarketMap;
    layoutMs: number;
    fps: number;
    source: 'api' | 'fixture';
    onreset: () => void;
  }

  let { map, layoutMs, fps, source, onreset }: Props = $props();

  const fpsTone = $derived(fps >= 50 ? 'good' : fps >= 30 ? 'warn' : 'bad');
</script>

<header class="bar glass">
  <div class="brand">
    <span class="dot"></span>
    <strong>시장 지도</strong>
    <span class="schema">{map.schema_version}</span>
    {#if source === 'fixture'}
      <span class="chip fixture">fixture (dev)</span>
    {/if}
  </div>

  <div class="stats">
    <span class="stat"><b>{fmtInt(map.counts.nodes)}</b> 종목</span>
    <span class="sep">·</span>
    <span class="stat">KR <b>{fmtInt(map.counts.kr)}</b></span>
    <span class="stat">US <b>{fmtInt(map.counts.us)}</b></span>
    <span class="sep">·</span>
    <span class="stat">섹터 <b>{fmtInt(map.counts.sectors)}</b></span>
    <span class="sep">·</span>
    <span class="stat">시총 수집 <b>{fmtInt(map.counts.mcap_known)}</b> / {fmtInt(map.counts.nodes)}</span>
  </div>

  <div class="asof">
    <span>KR 분류 {fmtAsof(map.asof.kr_sector)}</span>
    <span>KR 시총 {fmtAsof(map.asof.kr_value)}</span>
    <span>US 유니버스 {fmtAsof(map.asof.us_universe)}</span>
  </div>

  <div class="right">
    <span class="layout-ms" title="레이아웃 계산 시간(동기 1회)">layout {fmtMs(layoutMs)}</span>
    <span class="fps {fpsTone}" aria-label="초당 프레임">{fps.toFixed(0)} fps</span>
    <button type="button" onclick={onreset}>전체</button>
  </div>
</header>

{#if map.blank_reasons.length > 0}
  <div class="blanks" role="status">
    <strong>수집 공백</strong>
    <ul>
      {#each map.blank_reasons as reason (reason)}
        <li>{reason}</li>
      {/each}
    </ul>
  </div>
{/if}

<style>
  .bar {
    position: absolute;
    top: 12px;
    left: 12px;
    right: 12px;
    z-index: 30;
    display: flex;
    align-items: center;
    gap: 18px;
    padding: 9px 14px;
    border-radius: 14px;
    font-size: 12.5px;
    color: var(--text-2);
    pointer-events: auto;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 0 0 auto;
  }
  .brand strong {
    color: var(--text-0);
    font-size: 13.5px;
    letter-spacing: -0.01em;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--accent);
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--accent) 22%, transparent);
  }
  .schema {
    font-size: 11px;
    color: var(--text-3);
    font-variant-numeric: tabular-nums;
  }
  .chip.fixture {
    font-size: 10.5px;
    padding: 2px 7px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--amber) 22%, transparent);
    border: 1px solid color-mix(in srgb, var(--amber) 42%, transparent);
    color: var(--amber);
  }

  .stats {
    display: flex;
    align-items: baseline;
    gap: 10px;
    flex-wrap: wrap;
  }
  .stats b {
    color: var(--text-0);
    font-variant-numeric: tabular-nums;
    font-weight: 600;
  }
  .sep {
    color: var(--line-2);
  }

  .asof {
    display: flex;
    gap: 12px;
    color: var(--text-3);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    margin-left: auto;
  }

  .right {
    display: flex;
    align-items: center;
    gap: 10px;
    flex: 0 0 auto;
  }
  .layout-ms {
    font-size: 11px;
    color: var(--text-3);
    font-variant-numeric: tabular-nums;
  }
  .fps {
    font-variant-numeric: tabular-nums;
    font-size: 11.5px;
    padding: 2px 8px;
    border-radius: 999px;
    border: 1px solid var(--line-1);
    background: rgba(255, 255, 255, 0.04);
  }
  .fps.good {
    color: var(--green);
  }
  .fps.warn {
    color: var(--amber);
  }
  .fps.bad {
    color: var(--red);
  }

  button {
    font: inherit;
    font-size: 12px;
    color: var(--text-1);
    background: rgba(255, 255, 255, 0.05);
    border: 1px solid var(--line-1);
    border-radius: 9px;
    padding: 4px 11px;
    cursor: pointer;
    transition: background 140ms ease, border-color 140ms ease;
  }
  button:hover {
    background: rgba(255, 255, 255, 0.1);
    border-color: var(--line-2);
  }
  button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  .blanks {
    /* 검색창(좌상단, 372px)과 겹치지 않게 오른쪽에 두고, 캔버스 조작을 막지 않는다. */
    position: absolute;
    top: 62px;
    left: auto;
    right: 12px;
    max-width: min(560px, calc(100% - 420px));
    pointer-events: none;
    z-index: 29;
    padding: 9px 14px;
    border-radius: 12px;
    background: color-mix(in srgb, var(--amber) 14%, rgba(18, 14, 6, 0.72));
    border: 1px solid color-mix(in srgb, var(--amber) 44%, transparent);
    color: var(--amber);
    font-size: 12px;
    backdrop-filter: blur(14px);
  }
  .blanks strong {
    display: block;
    margin-bottom: 3px;
  }
  .blanks ul {
    margin: 0;
    padding-left: 18px;
  }

  @media (max-width: 1400px) {
    .asof {
      display: none;
    }
  }
</style>
