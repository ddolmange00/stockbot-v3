<script lang="ts">
  /**
   * 지도·자료실 — plan/UI.md §5.7 "무엇이 무엇과 연결돼 있고, 봇은 무엇을 아는가"(단계 7, 원천 = §21 조회 모델).
   * 시장 지도(구 `/v2` 흡수 · #13 수정) · 관계망 · 지식 · 자료실. 국장·미장은 같은 배치·같은 깊이(시장 값만 다르다).
   */
  import { tabPath } from '../../nav';
  import PageFrame from '../PageFrame.svelte';
  import GraphTab from './GraphTab.svelte';
  import KnowledgeTab from './KnowledgeTab.svelte';
  import LibraryTab from './LibraryTab.svelte';
  import MapTab from './MapTab.svelte';

  let { tab }: { tab: string } = $props();
</script>

<PageFrame page="atlas" {tab} tabHref={(t) => tabPath('atlas', t)}>
  {#if tab === 'map'}
    <MapTab />
  {:else if tab === 'graph'}
    <GraphTab />
  {:else if tab === 'knowledge'}
    <KnowledgeTab />
  {:else if tab === 'library'}
    <LibraryTab />
  {/if}
</PageFrame>
