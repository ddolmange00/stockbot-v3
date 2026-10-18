<script lang="ts">
  /**
   * 시장 지도 서브탭 — 보기 둘: **지도**(트리맵, 기본 — DESK-1018 §3.2, 정민님 2026-10-18 결정 9) · **흐름**(흐름 지도 — plan/UI.md §5.7.1,
   * 2026-10-08 대표님 지시, 그대로 남김: 10-07 "구획 하나도 빼지 않는다"). 고른 보기는 브라우저에만 기억(보기 설정).
   */
  import { demandTopics, desk } from '../../data/client.svelte';
  import type { AtlasTopicId } from '../../data/protocol';
  import Segmented from '../../widgets/Segmented.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import FlowMap from './flow/FlowMap.svelte';
  import { atlasSelection } from './selection.svelte';
  import TreemapView from './treemap/TreemapView.svelte';

  type View = 'map' | 'flow';
  const KEY = 'ddolx.atlas.mapView';
  function load(): View {
    try {
      return localStorage.getItem(KEY) === 'flow' ? 'flow' : 'map';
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
    if (view === 'map') return demandTopics('atlas-treemap', [graphTopic, intradayTopic]);
  });
  const gState = $derived(market === 'KR' ? desk.atlasGraphKr : desk.atlasGraphUs);
  const iState = $derived(market === 'KR' ? desk.atlasIntradayKr : desk.atlasIntradayUs);
</script>

<div class="views">
  <Segmented label="지도 보기" options={[{ id: 'map', label: '지도' }, { id: 'flow', label: '흐름' }]} value={view} onchange={(v) => pick(v as View)} />
  {#if view === 'map'}
    <Segmented label="시장" options={MARKETS} value={market} onchange={(m) => (atlasSelection.market = m)} />
  {/if}
</div>

{#if view === 'flow'}
  <FlowMap />
{:else if gState.env?.data && gState.env.data.market === market}
  <TreemapView doc={gState.env.data} intraday={iState.env?.data ?? null} />
{:else if gState.kind === 'error'}
  <ErrorState error={gState.error} retryAt={gState.retryAt} pending={false} />
{:else}
  <SkLines lines={8} />
{/if}

<style>
  .views {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 16px;
    margin-bottom: 8px;
  }
</style>
