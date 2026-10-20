<script lang="ts">
  /**
   * 섹터 탭(정민님 10-19 — 수급·주주에서 분리): 맨 위 한 줄 = 서버 값으로 쓴 이 종목의 자리(섹터 · 업종 · 섹터 안 시총 순위 · 러너 섹터 순위 ·
   * RS · 백분위 · 띠), 왼쪽 = 러너 섹터 상대강도 막대(`SectorRsBars`), 오른쪽 = 지도·자료실 관계망과 **같은 카드**(`InfoCard`)를 이 종목으로:
   * 시총·비중·52주 위치 · 상대강도(수익률 · 분야·섹터·시장 대비 · 섹터 안 자리) · 1단 판정 요약 · 연결(같은 분야 선두·강한/약한 · 동일 발행사 ·
   * 대응 분야). 그래프 그림은 관계망 정본 한 곳(지도·자료실) — 여기서는 [관계망에서 보기]로 그 종목을 고른 채 연다.
   * 카드 안 목록을 누르면 이 칸의 선택만 바뀐다(관계망과 같음). 값은 서버 `ui.sector_graph.v1` 그대로.
   */
  import type { AtlasMarket, SectorGraphData } from '../../../data/atlas';
  import { demandTopics, desk } from '../../../data/client.svelte';
  import type { RuntimeMarket } from '../../../data/runtime';
  import { analysisPath } from '../../../nav';
  import { router } from '../../../router.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import ErrorState from '../../../widgets/state/ErrorState.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { buildWorld, toKey, toSel, type ColorBasis, type Selection } from '../../atlas/constellation';
  import InfoCard from '../../atlas/InfoCard.svelte';
  import { bandText, rsText } from '../../atlas/runnerView';
  import SectorRsBars from './SectorRsBars.svelte';
  import { viewport } from '../../atlas/narrow.svelte';
  import { atlasSelection } from '../../atlas/selection.svelte';

  let {
    market,
    symbol,
    place = null,
  }: {
    market: RuntimeMarket;
    symbol: string;
    /** 머리 · 관계 응답의 이 종목 분류와 섹터 안 시총 순위(서버 값 — 이름은 백엔드 한국어 이름, 없으면 원문). */
    place?: { sector: string | null; sectorName: string | null; industry: string | null; rank: number | null; of: number | null } | null;
  } = $props();

  $effect(() => demandTopics('analysis-sector-place', ['atlasGraphKr', 'atlasGraphUs']));
  const kr = $derived<SectorGraphData | null>(desk.atlasGraphKr.env?.data ?? null);
  const us = $derived<SectorGraphData | null>(desk.atlasGraphUs.env?.data ?? null);
  const mine = $derived(market === 'KR' ? desk.atlasGraphKr : desk.atlasGraphUs);
  const mineDoc = $derived(market === 'KR' ? kr : us);
  const world = $derived(buildWorld(kr, us, 'both', viewport.aspect));
  const code = $derived(market === 'US' ? symbol.toUpperCase() : symbol);
  const home = $derived<Selection>(toSel(world, { kind: 'node', market: market as AtlasMarket, code }));

  let window = $state(20);
  let basis = $state<ColorBasis>('sector');
  /** 카드 안에서 고른 것(없으면 이 종목). 종목이 바뀌면 이 종목으로. */
  let picked = $state<{ for: string; sel: Selection } | null>(null);
  const selection = $derived<Selection>(picked && picked.for === `${market}:${code}` ? picked.sel : home);

  /** 러너 섹터 단면에서 이 종목 섹터의 줄(분류 원문이 같을 때만). */
  const myRow = $derived(
    place?.sector && mineDoc?.rs_runner?.status === 'READY' ? (mineDoc.rs_runner.sectors.find((r) => r.sector === place?.sector) ?? null) : null,
  );
  /** 맨 위 한 줄 — 서버 값만 잇는다(판정 · 문장을 만들지 않는다). */
  const finding = $derived.by(() => {
    const parts: string[] = [];
    const name = place?.sectorName ?? place?.sector ?? null;
    if (name) parts.push(place?.industry ? `${name} · ${place.industry}` : name);
    if (place?.rank !== null && place?.rank !== undefined) parts.push(`섹터 안 시총 ${place.rank}/${place.of ?? '—'}위`);
    if (myRow) {
      const band = bandText(myRow);
      parts.push(`러너 섹터 ${myRow.rank}/${myRow.n_sectors}위 · RS ${rsText(myRow.rs_pct)}${myRow.pctile === null ? '' : ` · 백분위 ${myRow.pctile.toFixed(0)}`}${band ? ` · ${band}` : ''}`);
    }
    return parts.length ? parts.join(' · ') : null;
  });

  function lookInGraph(sel: Selection) {
    atlasSelection.window = window;
    atlasSelection.basis = basis;
    const key = toKey(world, sel);
    // The relation view centres on `atlasSelection.market`/`code` (RelationFocus) — set them, not only the
    // camera key: 2026-10-20 AMD's [그림에서 보기] opened the KR default (두산) because only `lookAt` ran.
    if (key?.kind === 'node') atlasSelection.pick(key.market, key.code);
    else if (key?.kind === 'field') {
      atlasSelection.market = key.market;
      atlasSelection.lookAt(key);
    } else atlasSelection.lookAt(key);
    router.navigate('/atlas/graph');
  }
</script>

{#if finding}<h3 class="finding">{finding}</h3>{/if}
<div class="two">
<section class="rs" aria-label="러너 섹터 상대강도">
  <h4 class="sub">섹터 상대강도</h4>
  {#if mineDoc?.rs_runner}
    <SectorRsBars block={mineDoc.rs_runner} mine={place?.sector ?? null} />
  {:else if mine.kind === 'error' && !mine.env}
    <ErrorState error={mine.error} retryAt={mine.retryAt} pending={false} />
  {:else if !mineDoc}
    <SkLines lines={6} label="섹터 상대강도" />
  {/if}
</section>
<section class="me" aria-label="이 종목의 섹터 안 자리">
  <h4 class="sub">섹터 안 자리</h4>
{#if !kr || !us}
  {#if mine.kind === 'error' && !mine.env}
    <ErrorState error={mine.error} retryAt={mine.retryAt} pending={false} />
  {:else}
    <SkLines lines={6} label="섹터 안 자리" />
  {/if}
{:else if home === null}
  <p class="note">이 종목은 관계망에 없습니다 — 생산자가 업종을 분류하지 않았거나 지도 명부 밖(분류 없는 종목은 어느 분야에도 잇지 않음).</p>
{:else}
  <div class="controls">
    <div class="seg" role="group" aria-label="상대강도 창">
      {#each [20, 60] as w (w)}
        <button type="button" aria-pressed={window === w} onclick={() => (window = w)}>{w}세션</button>
      {/each}
    </div>
    <div class="seg" role="group" aria-label="비교 기준">
      <button type="button" aria-pressed={basis === 'sector'} onclick={() => (basis = 'sector')}>섹터 대비</button>
      <button type="button" aria-pressed={basis === 'field'} onclick={() => (basis = 'field')}>분야 대비</button>
    </div>
    <button type="button" class="look" onclick={() => lookInGraph(selection ?? home)}>관계망에서 보기 →</button>
  </div>
  <div class="card">
    <InfoCard
      {world}
      {selection}
      {window}
      {basis}
      onselect={(sel) => (picked = { for: `${market}:${code}`, sel })}
      onlook={lookInGraph}
      onopen={(m, c) => router.navigate(analysisPath(m, c))}
      onquick={(m, c, el) => overlays.open('drawer', { type: 'symbol', market: m, code: c }, { returnFocus: el })}
      onclose={() => (picked = null)}
    />
  </div>
{/if}
</section>
</div>

<style>
  .finding {
    margin: 0 0 12px;
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
    text-wrap: balance;
  }

  .two {
    display: grid;
    grid-template-columns: minmax(0, 0.8fr) minmax(0, 1.2fr);
    gap: 0 var(--gutter, 32px);
    align-items: start;
  }

  @media (max-width: 1100px) {
    .two {
      grid-template-columns: minmax(0, 1fr);
      gap: 20px;
    }
  }

  .rs,
  .me {
    min-width: 0;
  }

  .sub {
    margin: 0 0 8px;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink2);
  }

  .note {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .controls {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 14px;
    margin: 6px 0 10px;
  }

  .seg {
    display: inline-flex;
    gap: 2px;
    padding: 2px;
    border-radius: var(--r-chip);
    background: var(--s2);
  }

  .seg button {
    padding: 3px 10px;
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .seg button[aria-pressed='true'] {
    background: var(--s1);
    color: var(--ink);
    font-weight: 600;
  }

  .look {
    font-size: var(--fs-13);
    color: var(--ink2);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .seg button:focus-visible,
  .look:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  .card {
    min-width: 0;
    overflow-x: auto;
  }
</style>
