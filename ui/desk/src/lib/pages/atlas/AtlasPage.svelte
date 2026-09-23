<script lang="ts">
  /** 지도·자료실 페이지 — 단계 0 자리표시(서브탭 질문 · §5 영역 · §13 연결 단계). */
  import { pageDef, tabPath } from '../../nav';
  import PageFrame from '../PageFrame.svelte';
  import Placeholder from '../Placeholder.svelte';
  import { ATLAS } from './spec';

  let { tab }: { tab: string } = $props();

  const spec = $derived(ATLAS[tab]);
</script>

<PageFrame page="atlas" {tab} tabHref={(t) => tabPath('atlas', t)}>
  <Placeholder {spec} pageQuestion={pageDef('atlas').question} />
</PageFrame>
