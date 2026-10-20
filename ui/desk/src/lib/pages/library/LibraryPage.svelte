<script lang="ts">
  /**
   * 자료실 — 2026-10-21 정보구조 v2: 옛 지도·자료실의 지식 + 자료실을 한 화면에(정민님 "차이가 없다"). 시장 지도 · 관계망은 브리핑 하위 탭으로 옮겼다.
   * 이 단계는 두 목록을 위아래로 잇기만 한다(한 목록으로 다시 짜는 일은 v2 2단계 몫). 원천 = §21 조회 모델(KnowledgeTab · LibraryTab 그대로).
   */
  import PageFrame from '../PageFrame.svelte';
  import KnowledgeTab from '../atlas/KnowledgeTab.svelte';
  import LibraryTab from '../atlas/LibraryTab.svelte';

  let { tab }: { tab: string } = $props();
</script>

<PageFrame page="library" {tab} tabHref={() => '/library'}>
  <div class="lib">
    <KnowledgeTab />
    <LibraryTab />
  </div>
</PageFrame>

<style>
  .lib {
    display: grid;
    gap: var(--sp-24);
    min-width: 0;
  }
</style>
