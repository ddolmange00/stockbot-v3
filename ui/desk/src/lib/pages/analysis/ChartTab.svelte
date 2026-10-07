<script lang="ts">
  /**
   * 차트 탭(§5.4) — 큰 차트 작업면(일봉 · 5분 · 1분, 겹침 토글) · 공시 핀 목록(같은 날 같은 제목은 한 줄) · 기술지표 표
   * (분석 정본 기술지표 원값을 읽는 이름으로 — 리비전·봉 수 같은 메타는 "출처").
   */
  import type { BotEnvelope, ChartEnvelope, ChartTf, OverviewBody } from '../../data/instrument';
  import type { FetchError } from '../../data/protocol';
  import { overlays } from '../../shell/overlay.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import Section from '../auto/Section.svelte';
  import ChartPanel from './ChartPanel.svelte';
  import SourceNote from './SourceNote.svelte';
  import { field, kstShort, levelsOf, numberText } from './view';
  import { PlanTracker } from './plan.svelte';
  import { mergeLevels, planBoxes, planLevels, runnerZoneBox } from './planView';

  let {
    market,
    symbol,
    body,
    chart,
    chartError,
    chartPending,
    chartSince = null,
    tf,
    ontf,
    bot,
    onchartretry,
    withChart = true,
  }: {
    market: 'KR' | 'US';
    symbol: string;
    body: OverviewBody | null;
    chart: ChartEnvelope | null;
    chartError: FetchError | null;
    chartPending: boolean;
    chartSince?: number | null;
    tf: ChartTf;
    ontf: (tf: ChartTf) => void;
    bot: BotEnvelope | null;
    onchartretry: () => void;
    /** false = 머리의 차트가 이미 보이는 자리(종목분석 서브탭 줄 아래) — 기술지표 표 · 공시 핀만. */
    withChart?: boolean;
  } = $props();

  // 지금 계획의 선·자리 상자(서버 좌표) — 종합 탭과 같은 계획(30초 안이면 받은 값을 다시 쓴다).
  const plan = new PlanTracker();
  $effect(() => {
    plan.set(market, symbol);
  });
  const levels = $derived(mergeLevels(bot ? levelsOf(bot.data.scenario_cards, bot.data.positions) : [], planLevels(plan.data?.chart.lines ?? [])));
  // 러너 지지 존(세대 17)이 먼저, 그다음 계획 자리(데스크 존 계산).
  const runnerZone = $derived(bot?.data.structure_zone ?? null);
  const planZones = $derived([...runnerZoneBox(runnerZone, chart?.data.bars ?? []), ...planBoxes(plan.data, chart?.data.bars ?? [])]);
  const pins = $derived(body?.disclosure_marks.filter((m) => m.date !== null) ?? []);
  const marks = $derived(tf === 'D1' ? pins.map((m) => ({ id: m.id, date: m.date as string, label: m.title ?? m.id })) : []);
  const first = $derived(chart?.data.bars?.[0]?.date ?? null);
  const pinGroups = $derived.by(() => {
    const out: { key: string; date: string; title: string; ids: string[] }[] = [];
    for (const m of first ? pins.filter((p) => (p.date as string) >= first) : pins) {
      const title = m.title ?? '제목 없음';
      const last = out.at(-1);
      if (last && last.date === m.date && last.title === title) last.ids.push(m.id);
      else out.push({ key: m.id, date: m.date as string, title, ids: [m.id] });
    }
    return out;
  });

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

  function openEvent(id: string) {
    overlays.open('modal', { type: 'instrumentEvent', market, symbol, id });
  }
</script>

<div class="stack">
  {#if withChart}
    <Section id="ch" title="차트 작업면">
      <ChartPanel env={chart} error={chartError} pending={chartPending} since={chartSince} {levels} {planZones} {runnerZone} {marks} {tf} {ontf} height={540} onretry={onchartretry} onmark={openEvent} />
    </Section>
  {/if}

  <div class="cols">
    <Section id="tech" title="기술지표">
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
    </Section>

    <Section id="pins" title="차트 구간 공시">
      <ol class="pins">
        {#each pinGroups as g (g.key)}
          <li>
            <span class="d tnum">{g.date.slice(5, 7)}.{g.date.slice(8, 10)}</span>
            <button type="button" onclick={() => openEvent(g.ids[0])}>{g.title}{#if g.ids.length > 1}<span class="n"> ×{g.ids.length}</span>{/if}</button>
          </li>
        {:else}
          <li class="meta">차트 구간 안의 공시 없음</li>
        {/each}
      </ol>
    </Section>
  </div>
</div>

<style>
  .stack {
    display: grid;
    gap: var(--sp-24);
  }

  .cols {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    gap: var(--sp-24) var(--gutter);
  }

  @media (max-width: 1100px) {
    .cols {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  .meta {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .read {
    display: grid;
  }

  .read div {
    display: flex;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 2px 12px;
    padding: 5px 0;
    border-bottom: 1px solid var(--line);
  }

  dt {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  dd {
    font-size: var(--fs-14);
    color: var(--ink);
  }

  .pins {
    display: grid;
  }

  .pins li {
    display: flex;
    gap: 10px;
    align-items: baseline;
    padding: 6px 0;
    border-top: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  .d {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .n {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .pins button {
    text-align: left;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .pins button:hover {
    text-decoration: underline;
  }

  /* 손가락: 공시 줄 전체 높이를 누름 영역으로(40px 이상). */
  @media (pointer: coarse) {
    .pins li {
      align-items: center;
      padding: 0;
    }

    .pins button {
      flex: 1 1 auto;
      min-height: 40px;
    }
  }
</style>
