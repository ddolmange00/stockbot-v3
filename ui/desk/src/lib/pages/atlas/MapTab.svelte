<script lang="ts">
  /**
   * 브리핑 › 시장 지도 — 보기 둘(`mapView.ts`): **지도**(트리맵, 기본 — DESK-1018 §3.2, 정민님 2026-10-18 결정 9) · **흐름**(흐름 지도 —
   * plan/UI.md §5.7.1; 로테이션 히트맵 · 분기 펀드는 흐름 안의 표시 전환). 2026-10-21 정민님 "시장지도에도 흐름이 있는데 흐름·회전 탭이
   * 왜 또 있지" — 흐름·회전 탭을 지우고 이 한 화면에 모았다. 고른 보기는 주소 `?view=` 와 브라우저 저장 한 열쇠.
   * 시장은 브리핑 머리의 국장 · 미장(`market`)을 따른다.
   */
  import { untrack } from 'svelte';
  import { demandTopics, desk } from '../../data/client.svelte';
  import type { AtlasMarket } from '../../data/atlas';
  import type { AtlasTopicId } from '../../data/protocol';
  import Segmented from '../../widgets/Segmented.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import FlowMap from './flow/FlowMap.svelte';
  import { router } from '../../router.svelte';
  import { atlasSelection } from './selection.svelte';
  import TreemapView from './treemap/TreemapView.svelte';
  import { MAP_VIEWS, loadMapView, saveMapView, type MapView } from './mapView';

  let {
    market: driven,
  }: {
    /** 브리핑 시장(v2 — 주면 이 화면은 시장 선택을 그리지 않고 브리핑 머리의 국장 · 미장을 따른다). */
    market?: AtlasMarket;
  } = $props();

  /** 흐름 지도 진입 주소(`/brief/map/:시장(/:이름)` — 브리핑 섹터 구역 · 섹터 퀵이 맡긴 자리). */
  const deepLink = () => {
    const r = router.route;
    return r.kind === 'page' && r.page === 'brief' && r.tab === 'map' && r.market !== null;
  };
  let view = $state<MapView>(loadMapView(deepLink()));
  // 이미 이 탭에 있는데 다른 주소로 다시 오면(섹터 퀵 → `/brief/map/:시장/:이름?view=flow`) 그 주소의 보기로 — `?view=` 가 먼저.
  $effect(() => {
    const link = deepLink();
    untrack(() => (view = loadMapView(link)));
  });
  function pick(v: MapView) {
    view = v;
    saveMapView(v);
  }
  const MARKETS = [
    { id: 'KR' as const, label: '국장' },
    { id: 'US' as const, label: '미장' },
  ];

  // 브리핑 시장을 따를 때: 브리핑 → 지도(시장 바꿈), 지도 안에서 다른 시장으로 건너가면(흐름 주소 · 짝 종목) → 브리핑 시장도.
  $effect(() => {
    if (driven !== undefined) atlasSelection.market = driven;
  });
  $effect(() => {
    const m = atlasSelection.market;
    if (untrack(() => driven) !== undefined && m !== untrack(() => driven)) router.setBriefMarket(m);
  });
  const market = $derived(atlasSelection.market);
  const graphTopic = $derived<AtlasTopicId>(market === 'KR' ? 'atlasGraphKr' : 'atlasGraphUs');
  const intradayTopic = $derived<AtlasTopicId>(market === 'KR' ? 'atlasIntradayKr' : 'atlasIntradayUs');
  $effect(() => {
    // 국장 시장 폭(요약 줄) = ui.market_context.v1 kr_breadth_* — 지도가 직접 세지 않는다.
    if (view === 'map') return demandTopics('atlas-treemap', market === 'KR' ? [graphTopic, intradayTopic, 'marketContext'] : [graphTopic, intradayTopic]);
  });
  const gState = $derived(market === 'KR' ? desk.atlasGraphKr : desk.atlasGraphUs);
  const iState = $derived(market === 'KR' ? desk.atlasIntradayKr : desk.atlasIntradayUs);
</script>

{#snippet controls()}
  {#if driven === undefined}<Segmented label="시장" options={MARKETS} value={market} onchange={(m) => (atlasSelection.market = m)} />{/if}
  <Segmented label="지도 보기" options={MAP_VIEWS} value={view} onchange={(v) => pick(v as MapView)} />
{/snippet}

{#if view === 'map' && !(gState.env?.data && gState.env.data.market === market)}
  <div class="views">{@render controls()}</div>
{/if}

{#if view === 'flow'}
  <FlowMap {controls} />
{:else if gState.env?.data && gState.env.data.market === market}
  <TreemapView doc={gState.env.data} intraday={iState.env?.data ?? null} {controls} />
{:else if gState.kind === 'error'}
  <ErrorState error={gState.error} retryAt={gState.retryAt} pending={false} />
{:else}
  <SkLines lines={8} />
{/if}

<style>
  .views {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px 18px;
    padding: 12px 0 10px;
  }
</style>
