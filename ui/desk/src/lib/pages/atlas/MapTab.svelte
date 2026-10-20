<script lang="ts">
  /**
   * 시장 지도 서브탭 — 보기 셋: **지도**(트리맵, 기본 — DESK-1018 §3.2, 정민님 2026-10-18 결정 9) · **흐름**(흐름 지도 — plan/UI.md §5.7.1,
   * 2026-10-08 대표님 지시, 그대로 남김: 10-07 "구획 하나도 빼지 않는다") · **로테이션**(섹터 로테이션 히트맵 — DESK-1018 §3.6 C9′
   * `ui.sector_rotation.v1`). 고른 보기는 브라우저에만 기억(보기 설정).
   * 2026-10-21 정보구조 v2: 브리핑 · 시장 지도 탭과 흐름·회전 탭이 같은 보기 셋(지도 · 흐름 · 로테이션 — 시안 V2BriefMap 보기 세그먼트)을
   * 그리고 탭은 처음 보기(`initial`)만 정한다. 시장은 브리핑 머리의 국장 · 미장(`market`)을 따른다. 보기가 하나면 보기 선택을 그리지 않는다.
   */
  import { untrack } from 'svelte';
  import { demandTopics, desk } from '../../data/client.svelte';
  import type { AtlasMarket } from '../../data/atlas';
  import type { AtlasTopicId } from '../../data/protocol';
  import Segmented from '../../widgets/Segmented.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import FlowMap from './flow/FlowMap.svelte';
  import RotationHeatmap from './rotation/RotationHeatmap.svelte';
  import { router } from '../../router.svelte';
  import { atlasSelection } from './selection.svelte';
  import TreemapView from './treemap/TreemapView.svelte';

  type View = 'map' | 'flow' | 'rotation';
  let {
    views = ['map', 'flow', 'rotation'],
    initial,
    market: driven,
  }: {
    views?: readonly View[];
    /** 처음 보기(브리핑 시장 지도 탭 = 지도, 흐름·회전 탭 = 흐름 — 흐름·회전 탭은 기억한 로테이션이면 로테이션). */
    initial?: View;
    /** 브리핑 시장(v2 — 주면 이 화면은 시장 선택을 그리지 않고 브리핑 머리의 국장 · 미장을 따른다). */
    market?: AtlasMarket;
  } = $props();
  const VIEW_LABEL: Record<View, string> = { map: '지도', flow: '흐름', rotation: '로테이션' };
  const KEY = 'ddolx.atlas.mapView';
  /** 기억한 보기 — 이 자리에서 고를 수 없는 보기면 첫 보기(시장 지도 탭이 흐름으로 열리지 않게). 흐름 지도 진입 주소(/brief/flow/:시장)면 흐름. */
  function load(): View {
    const r = router.route;
    if (initial !== undefined) {
      if (views.includes('flow') && r.kind === 'page' && r.page === 'brief' && r.tab === 'flow' && r.market) return 'flow';
      let kept: string | null = null;
      try {
        kept = localStorage.getItem(KEY);
      } catch {
        kept = null;
      }
      return initial === 'flow' && kept === 'rotation' && views.includes('rotation') ? 'rotation' : initial;
    }
    if (views.includes('flow') && r.kind === 'page' && r.page === 'brief' && r.tab === 'flow' && r.market) return 'flow';
    try {
      const kept = localStorage.getItem(KEY);
      const v: View = kept === 'flow' || kept === 'rotation' ? kept : 'map';
      return views.includes(v) ? v : views[0];
    } catch {
      return views[0];
    }
  }
  let view = $state<View>(load());
  function pick(v: View) {
    view = v;
    try {
      localStorage.setItem(KEY, v);
    } catch {
      /* 보기 설정만 — 저장 못 해도 화면은 그대로 */
    }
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
  {#if views.length > 1}
    <Segmented label="지도 보기" options={views.map((id) => ({ id, label: VIEW_LABEL[id] }))} value={view} onchange={(v) => pick(v as View)} />
  {/if}
{/snippet}

{#if view === 'map' && !(gState.env?.data && gState.env.data.market === market)}
  <div class="views">{@render controls()}</div>
{/if}

{#if view === 'flow'}
  <FlowMap {controls} />
{:else if view === 'rotation'}
  <RotationHeatmap {market} {controls} />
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
