<script lang="ts">
  /**
   * 차트 작업면(2026-10-14 개편 — 옛 차트 탭) — 첫 화면 차트의 [크게]나 주소 `/analysis/:시장/:종목/chart` 로 여는 전체 화면 층.
   * 왼쪽 = 큰 차트(일·주·월·5분·1분, 지표 창에서 고른 겹침 전부 — 예산 보기 아님), 오른쪽 = 기술지표 표(분석 정본 원값을 읽는 이름으로).
   * 닫으면(Esc · 닫기) 문서로 돌아간다. 값은 서버 그대로 — 화면은 지표를 계산하지 않는다.
   */
  import { tick } from 'svelte';
  import type { ChartEnvelope, ChartTf, OverviewBody, StructureZone } from '../../../data/instrument';
  import type { FetchError } from '../../../data/protocol';
  import Blank from '../../../widgets/state/Blank.svelte';
  import type { Level, Mark, PlanBox } from '../CandleChart.svelte';
  import ChartPanel from '../ChartPanel.svelte';
  import SourceNote from '../SourceNote.svelte';
  import SetupList from '../rail/SetupList.svelte';
  import type { Bar } from '../../../data/instrument';
  import type { SetupItem, SetupOverlay } from '../../../data/setups';
  import { field, kstShort, numberText } from '../view';

  let {
    title,
    body,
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
    body: OverviewBody | null;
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

  /** 기술지표 표 — 읽는 순서와 이름(값은 분석 정본 원값). */
  const TECH_ROWS: { label: string; keys: string[]; join?: string }[] = [
    { label: '이동평균 5 · 20 · 60 · 120 · 240', keys: ['sma5', 'sma20', 'sma60', 'sma120', 'sma240'], join: ' · ' },
    { label: '볼린저 하단 · 중심 · 상단', keys: ['bb_lower', 'bb_mid', 'bb_upper'], join: ' · ' },
    { label: 'RSI(14)', keys: ['rsi14'] },
    { label: 'ATR(14)', keys: ['atr14'] },
    { label: '252봉 고 · 저', keys: ['high_252', 'low_252'], join: ' · ' },
    { label: '전일 고 · 저', keys: ['prior_high', 'prior_low'], join: ' · ' },
    { label: '스윙 지지 · 저항', keys: ['swing_support', 'swing_resistance'], join: ' · ' },
    { label: '거래 집중 가격 · 가치 영역', keys: ['vp_poc', 'vp_val', 'vp_vah'], join: ' · ' },
    { label: '위 매물대 하단 · 상단 · 강도', keys: ['supply_zone_lo', 'supply_zone_hi', 'supply_zone_strength'], join: ' · ' },
    { label: '베타', keys: ['beta'] },
    { label: '실현 변동성 · 잔차 변동성(연 %)', keys: ['realized_vol_annual_pct', 'residual_vol_annual_pct'], join: ' · ' },
  ];
  const tech = $derived(body?.technicals.value ?? null);
  const techRows = $derived(TECH_ROWS.filter((r) => r.keys.some((k) => typeof field(tech, k) === 'number')));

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
    <aside class="side" aria-label="기술 지표 · 셋업">
      <h3>기술 지표</h3>
      {#if techRows.length}
        <dl class="read">
          {#each techRows as r (r.label)}
            <div><dt>{r.label}</dt><dd class="tnum">{r.keys.map((k) => (typeof field(tech, k) === 'number' ? numberText(field(tech, k)) : '—')).join(r.join ?? '')}</dd></div>
          {/each}
        </dl>
        <p class="meta">
          <SourceNote
            lines={[
              body?.technicals.as_of ? `종목분석 기술지표 · 기준 ${kstShort(body.technicals.as_of)}` : '종목분석 기술지표',
              typeof field(tech, 'bar_count') === 'number' ? `봉 ${field(tech, 'bar_count')}개로 계산` : null,
              typeof field(tech, 'beta_benchmark') === 'string' ? `베타 기준 ${field(tech, 'beta_benchmark')} · ${field(tech, 'beta_window_days') ?? '—'}일` : null,
            ]}
          />
        </p>
      {:else}
        <Blank reason={body?.technicals.blank_reason ?? '기술지표 없음'} compact />
      {/if}
      <div class="setups"><SetupList {market} {setups} {bars} {selected} {onpick} loaded={bars.length > 0} /></div>
    </aside>
  </div>
</div>

<style>
  .setups {
    margin-top: 18px;
  }

  .ws {
    position: fixed;
    inset: 0;
    z-index: var(--z-modal);
    display: grid;
    grid-template-rows: auto minmax(0, 1fr);
    background: var(--bg);
    padding: calc(env(safe-area-inset-top, 0px) + 12px) var(--gutter) calc(env(safe-area-inset-bottom, 0px) + 12px);
  }

  @media (prefers-reduced-motion: no-preference) {
    .setups {
    margin-top: 18px;
  }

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

  h3 {
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
  }

  .read {
    display: grid;
  }

  .read div {
    display: grid;
    gap: 2px;
    padding: 5px 0;
    border-bottom: 1px solid var(--line);
  }

  dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  dd {
    font-size: var(--fs-14);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .meta {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  @media (max-width: 1100px) {
    .body {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>
