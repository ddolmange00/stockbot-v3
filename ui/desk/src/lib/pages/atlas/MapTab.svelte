<script lang="ts">
  /**
   * 시장 지도 서브탭 — 보기 셋: **지도**(트리맵, 기본 — DESK-1018 §3.2, 정민님 2026-10-18 결정 9) · **흐름**(흐름 지도 — plan/UI.md §5.7.1,
   * 2026-10-08 대표님 지시, 그대로 남김: 10-07 "구획 하나도 빼지 않는다") · **로테이션**(섹터 로테이션 히트맵 — DESK-1018 §3.6 C9′
   * `ui.sector_rotation.v1`). 고른 보기는 브라우저에만 기억(보기 설정).
   */
  import { demandTopics, desk } from '../../data/client.svelte';
  import type { AtlasTopicId } from '../../data/protocol';
  import Segmented from '../../widgets/Segmented.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import FlowMap from './flow/FlowMap.svelte';
  import RotationHeatmap from './rotation/RotationHeatmap.svelte';
  import { atlasSelection } from './selection.svelte';
  import TreemapView from './treemap/TreemapView.svelte';

  type View = 'map' | 'flow' | 'rotation';
  const KEY = 'ddolx.atlas.mapView';
  function load(): View {
    try {
      const kept = localStorage.getItem(KEY);
      return kept === 'flow' || kept === 'rotation' ? kept : 'map';
    } catch {
      return 'map';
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
  {#if view === 'map' || view === 'rotation'}
    <Segmented label="시장" options={MARKETS} value={market} onchange={(m) => (atlasSelection.market = m)} />
  {/if}
  <Segmented
    label="지도 보기"
    options={[
      { id: 'map', label: '지도' },
      { id: 'flow', label: '흐름' },
      { id: 'rotation', label: '로테이션' },
    ]}
    value={view}
    onchange={(v) => pick(v as View)}
  />
{/snippet}

{#if view === 'flow' || (view === 'map' && !(gState.env?.data && gState.env.data.market === market))}
  <div class="views">{@render controls()}</div>
{/if}

{#if view === 'flow'}
  <FlowMap />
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
