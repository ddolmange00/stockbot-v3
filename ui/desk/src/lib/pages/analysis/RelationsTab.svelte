<script lang="ts">
  /**
   * 관계·섹터 탭(§5.4 · §21.2) — 지도·자료실 관계망과 **같은 그래프**를 이 종목 중심으로 연다: 두 시장 그래프 주제를 받아
   * 그 종목을 선택하고 그 분야로 카메라를 옮긴다(진입 한 번). 이후 클릭은 선택만(카드), 카메라는 단추로만.
   * 그 아래 = 분석 정본의 섹터 사실 한 줄 · 주요 주주 원문(지분 관계). 관계선은 관측 맥락이지 인과·신호가 아니다.
   */
  import type { AtlasMarket, SectorGraphData } from '../../data/atlas';
  import { demandTopics, desk } from '../../data/client.svelte';
  import type { RelationsBody } from '../../data/instrument';
  import type { RuntimeMarket } from '../../data/runtime';
  import { analysisPath } from '../../nav';
  import { router } from '../../router.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Section from '../auto/Section.svelte';
  import { buildWorld, type ColorBasis, type SelKey } from '../atlas/constellation';
  import GraphView from '../atlas/GraphView.svelte';
  import RunnerSectors from '../atlas/RunnerSectors.svelte';
  import { viewport } from '../atlas/narrow.svelte';
  import ValueView from '../brief/ValueView.svelte';
  import { ANALYSIS_KEY_LABELS } from './view';

  let { body, market, symbol }: { body: RelationsBody; market: RuntimeMarket; symbol: string } = $props();
  const s = $derived(body.sector);

  $effect(() => demandTopics('analysis-relations', ['atlasGraphKr', 'atlasGraphUs']));
  const kr = $derived<SectorGraphData | null>(desk.atlasGraphKr.env?.data ?? null);
  const us = $derived<SectorGraphData | null>(desk.atlasGraphUs.env?.data ?? null);
  const mine = $derived(market === 'KR' ? desk.atlasGraphKr : desk.atlasGraphUs);
  // 이 종목 시장의 러너 섹터 단면(세대 17) — 서버 값 그대로.
  const mineRunner = $derived((market === 'KR' ? kr : us)?.rs_runner ?? null);
  const world = $derived(buildWorld(kr, us, 'both', viewport.aspect));
  const code = $derived(market === 'US' ? symbol.toUpperCase() : symbol);
  const inGraph = $derived(world.byKey.has(`${market}:${code}`));

  let window = $state(20);
  let basis = $state<ColorBasis>('sector');
  let selected = $state<SelKey>(null);
  // 진입 = 그 종목 선택 + 그 분야로 카메라(종목이 바뀔 때마다 한 번).
  const focus = $derived<{ key: SelKey; seq: number } | null>(inGraph ? { key: { kind: 'node', market: market as AtlasMarket, code }, seq: [...`${market}:${code}`].reduce((a, c) => a * 31 + c.charCodeAt(0), 7) } : null);

  function open(m: AtlasMarket, c: string): void {
    router.navigate(analysisPath(m, c, 'relations'));
  }

  function quick(m: AtlasMarket, c: string, el: HTMLElement): void {
    overlays.open('drawer', { type: 'symbol', market: m, code: c }, { returnFocus: el });
  }
</script>

<div class="stack">
  <Section id="rel-graph" eyebrow="R1" title="섹터 안 관계도">
    <p class="line">
      {s.sector ?? '섹터 없음'}{s.industry ? ` · ${s.industry}` : ''}
      {#if s.sector_rank !== null}<span class="dim"> · 섹터 내 시총 {s.sector_rank} / {s.sector_peer_count ?? '—'}{s.rank_asof ? ` (${s.rank_asof})` : ''}</span>{/if}
    </p>
    <div class="controls">
      <div class="seg" role="group" aria-label="상대강도 창">
        {#each [20, 60] as w (w)}
          <button type="button" aria-pressed={window === w} onclick={() => (window = w)}>{w}세션</button>
        {/each}
      </div>
      <div class="seg" role="group" aria-label="색 기준">
        <button type="button" aria-pressed={basis === 'sector'} onclick={() => (basis = 'sector')}>섹터 대비</button>
        <button type="button" aria-pressed={basis === 'field'} onclick={() => (basis = 'field')}>분야 대비</button>
      </div>
    </div>
    {#if (kr ?? us)?.rs_desk}<p class="rs-runner">상대강도 — {(kr ?? us)?.rs_desk}</p>{/if}
    {#if mineRunner}<RunnerSectors block={mineRunner} />{/if}
    {#if !kr || !us}
      {#if mine.kind === 'error' && !mine.env}
        <ErrorState error={mine.error} retryAt={mine.retryAt} pending={false} />
      {:else}
        <SkLines lines={6} />
      {/if}
    {:else if !inGraph}
      <p class="why">이 종목은 관계망 그래프에 없습니다 — 생산자가 업종을 분류하지 않았거나 지도 명부 밖(분류 없는 종목은 어느 분야에도 잇지 않음).</p>
    {:else}
      <GraphView
        {world}
        fitKey="both"
        {window}
        {basis}
        showSpans={false}
        bind:selected
        {focus}
        height={520}
        label="이 종목이 속한 섹터 안의 분야·종목과 국장·미장 대응"
        onopen={open}
        onquick={quick}
      />
      <p class="why">크기 = 시총(시장별) · 색 = {basis === 'field' ? '분야' : '섹터'} 대비 {window}세션 · 점선 곡선 = 국장↔미장 대응 분야 · 실선 = 동일 발행사 · ▲▼ = 섹터 안 상위·하위 10% · 선은 관계가 있다는 뜻뿐(세기 아님).</p>
    {/if}
  </Section>

  <Section id="rel-holders" eyebrow="R2" title="주요 주주 · 지분 관계(원문)">
    {#if body.major_holders.value !== null && !(Array.isArray(body.major_holders.value) && body.major_holders.value.length === 0)}
      <ValueView value={body.major_holders.value} labels={ANALYSIS_KEY_LABELS} />
    {:else}
      <Blank reason={body.major_holders.blank_reason} />
    {/if}
  </Section>
</div>

<style>
  .stack {
    display: grid;
    gap: var(--sp-24);
    min-width: 0;
  }

  .line {
    font-size: var(--fs-14);
    color: var(--ink);
    margin-bottom: 6px;
  }

  .controls {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 12px;
    margin-bottom: 8px;
  }

  /* 상대강도가 러너에게 무엇인지 — 서버 문장 그대로(rs_runner). */
  .rs-runner {
    margin: 2px 0 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .seg {
    display: inline-flex;
    gap: 2px;
  }

  .seg button {
    min-height: 32px;
    padding: 4px 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    color: var(--ink2);
  }

  .seg button[aria-pressed='true'] {
    color: var(--ink);
    border-color: var(--ink2);
    font-weight: 600;
  }

  .why {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
    margin-top: 6px;
  }

  .dim {
    color: var(--ink3);
  }

  @media (pointer: coarse), (max-width: 760px) {
    .seg button {
      min-height: 40px;
    }
  }
</style>
