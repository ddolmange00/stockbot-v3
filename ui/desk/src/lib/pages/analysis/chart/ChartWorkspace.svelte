<script lang="ts">
  /**
   * 차트 작업면(2026-10-14 개편 — 옛 차트 탭) — 첫 화면 차트의 [크게]나 주소 `/analysis/:시장/:종목/chart` 로 여는 전체 화면 층.
   * 왼쪽 = 큰 차트(일·주·월·5분·1분, 지표 창에서 고른 겹침 전부 — 예산 보기 아님), 오른쪽 = 셋업 목록.
   * 닫으면(Esc · 닫기) 문서로 돌아간다. 기술지표 수치 표는 두지 않는다(정민님 10-26 — 기술지표 수치를 화면에 보이지 않음).
   */
  import { tick } from 'svelte';
  import type { ChartEnvelope, ChartTf, StructureZone } from '../../../data/instrument';
  import type { FetchError } from '../../../data/protocol';
  import type { Level, Mark, PlanBox } from '../CandleChart.svelte';
  import ChartPanel from '../ChartPanel.svelte';
  import SetupList from '../rail/SetupList.svelte';
  import type { Bar } from '../../../data/instrument';
  import type { SetupItem, SetupOverlay } from '../../../data/setups';

  let {
    title,
    chart,
    chartError,
    chartPending,
    chartSince = null,
    tf,
    ontf,
    levels,
    readingLevels,
    planZones,
    runnerZone,
    marks,
    onchartretry,
    onmark,
    onlevel,
    onclose,
    market,
    setups = null,
    bars = [],
    selected = null,
    onpick,
  }: {
    /** 종목 이름 · 코드(머리 줄). */
    title: string;
    chart: ChartEnvelope | null;
    chartError: FetchError | null;
    chartPending: boolean;
    chartSince?: number | null;
    tf: ChartTf;
    ontf: (tf: ChartTf) => void;
    levels: readonly Level[];
    readingLevels: readonly Level[];
    planZones: readonly PlanBox[];
    runnerZone: StructureZone | null;
    marks: readonly Mark[];
    onchartretry: () => void;
    onmark: (id: string) => void;
    onlevel?: (key: string | null) => void;
    onclose: () => void;
    market: 'KR' | 'US';
    /** 셋업 목록(정민님 10-19 시안 — 작업면 오른쪽에도 셋업 → 고르면 도형). */
    setups?: SetupOverlay | null;
    bars?: readonly Bar[];
    selected?: string | null;
    onpick: (item: SetupItem) => void;
  } = $props();

  let closeBtn = $state<HTMLButtonElement | null>(null);
  let returnTo: HTMLElement | null = null;
  let chartHeight = $state(560);

  $effect(() => {
    returnTo = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    tick().then(() => closeBtn?.focus());
    const fit = () => (chartHeight = Math.max(320, Math.round(window.innerHeight - 260)));
    fit();
    window.addEventListener('resize', fit);
    const prevOverflow = document.documentElement.style.overflow;
    document.documentElement.style.overflow = 'hidden';
    return () => {
      window.removeEventListener('resize', fit);
      document.documentElement.style.overflow = prevOverflow;
      returnTo?.focus?.();
    };
  });

  function onkey(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      onclose();
    }
  }
</script>

<svelte:window onkeydown={onkey} />

<div class="ws" role="dialog" aria-modal="true" aria-label="{title} 차트 작업면">
  <header class="hd">
    <h2>{title} <span class="dim">차트 작업면</span></h2>
    <button type="button" class="close" bind:this={closeBtn} onclick={onclose}>닫기 <kbd>Esc</kbd></button>
  </header>
  <div class="body">
    <div class="main">
      <ChartPanel env={chart} error={chartError} pending={chartPending} since={chartSince} {levels} {readingLevels} {planZones} {runnerZone} {marks} {tf} {ontf} height={chartHeight} onretry={onchartretry} {onmark} {onlevel} setupsInRail />
    </div>
    <aside class="side" aria-label="셋업">
      <div class="setups"><SetupList {market} {setups} {bars} {selected} {onpick} loaded={bars.length > 0} /></div>
    </aside>
  </div>
</div>

<style>
  .ws {
    position: fixed;
    inset: var(--vv-top) 0 calc(0px - var(--vv-bottom));
    z-index: var(--z-modal);
    display: grid;
    grid-template-rows: auto minmax(0, 1fr);
    background: var(--bg);
    padding: calc(env(safe-area-inset-top, 0px) + 12px) var(--gutter) calc(env(safe-area-inset-bottom, 0px) + 12px);
  }

  @media (prefers-reduced-motion: no-preference) {
    .ws {
      animation: ws-in var(--dur-modal) var(--ease);
    }
  }

  @keyframes ws-in {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
    to {
      opacity: 1;
      transform: none;
    }
  }

  .hd {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 12px;
    padding-bottom: 10px;
    border-bottom: 1px solid var(--line);
  }

  h2 {
    font-size: var(--fs-18);
    font-weight: 600;
    color: var(--ink);
  }

  .dim {
    font-size: var(--fs-13);
    font-weight: 400;
    color: var(--ink3);
  }

  .close {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .close:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  kbd {
    font-family: var(--f-mono);
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .body {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(260px, 320px);
    gap: var(--gutter);
    min-height: 0;
    padding-top: 12px;
    overflow: auto;
  }

  .main {
    min-width: 0;
  }

  .side {
    display: grid;
    align-content: start;
    gap: 8px;
    min-width: 0;
  }

  @media (max-width: 1100px) {
    .body {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>
