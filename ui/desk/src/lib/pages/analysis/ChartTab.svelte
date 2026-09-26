<script lang="ts">
  /**
   * 차트 탭(§5.4) — 전체 차트 작업면: lake 완료 일봉 + 러너 레벨 + 공시 핀(번호 목록) · 생산자 기술지표(원값 — 미장 33필드, 국장은 사유) ·
   * 원천 기록(읽은 달 · 스키마 · id 체계). 멀티 TF·실시간 분봉·비교 겹침은 조회 모델이 없어 시간틀 단추가 서버 사유로 꺼진다.
   */
  import type { BotEnvelope, ChartEnvelope, OverviewBody } from '../../data/instrument';
  import type { FetchError } from '../../data/protocol';
  import { overlays } from '../../shell/overlay.svelte';
  import Section from '../auto/Section.svelte';
  import BlockView from './BlockView.svelte';
  import ChartPanel from './ChartPanel.svelte';
  import { levelsOf } from './view';

  let {
    market,
    symbol,
    body,
    chart,
    chartError,
    chartPending,
    bot,
    onchartretry,
  }: {
    market: 'KR' | 'US';
    symbol: string;
    body: OverviewBody | null;
    chart: ChartEnvelope | null;
    chartError: FetchError | null;
    chartPending: boolean;
    bot: BotEnvelope | null;
    onchartretry: () => void;
  } = $props();

  const levels = $derived(bot ? levelsOf(bot.data.scenario_cards, bot.data.positions) : []);
  const pins = $derived(body?.disclosure_marks.filter((m) => m.date !== null) ?? []);
  const marks = $derived(pins.map((m) => ({ id: m.id, date: m.date as string, label: m.title ?? m.id })));
  const first = $derived(chart?.data.bars?.[0]?.date ?? null);
  const inRange = $derived(first ? pins.filter((m) => (m.date as string) >= first) : pins);

  function openEvent(id: string) {
    overlays.open('modal', { type: 'instrumentEvent', market, symbol, id });
  }
</script>

<div class="stack">
  <Section id="ch" eyebrow="C1" title="차트 작업면">
    <ChartPanel env={chart} error={chartError} pending={chartPending} {levels} {marks} height={520} onretry={onchartretry} onmark={openEvent} />
    {#if chart}
      <p class="meta mono">읽은 달 {chart.data.months_read.length} · 스키마 {chart.data.schema_versions.join(', ') || '—'} · id 체계 {chart.data.id_schemes.join(', ') || '—'} · {chart.data.as_of_blank_reason ?? ''}</p>
    {/if}
  </Section>

  <Section id="pins" eyebrow="C2" title="공시 핀">
    <ol class="pins">
      {#each inRange as m, i (m.id)}
        <li>
          <span class="n mono">{i + 1}</span>
          <span class="d tnum">{m.date}</span>
          <button type="button" onclick={() => openEvent(m.id)}>{m.title ?? m.id}</button>
        </li>
      {:else}
        <li class="meta">차트 구간 안의 공시 없음</li>
      {/each}
    </ol>
  </Section>

  {#if body}
    <BlockView block={body.technicals} title="기술지표(생산자 원값)" />
  {/if}
</div>

<style>
  .stack {
    display: grid;
    gap: var(--sp-24);
  }

  .meta {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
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

  .n {
    color: var(--accent);
  }

  .d {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .pins button {
    text-align: left;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .pins button:hover {
    text-decoration: underline;
  }
</style>
