<script lang="ts">
  /** 시장 후보 페이지 — 단계 0 자리표시(서브탭 질문 · §5 영역 · §13 연결 단계). */
  import { pageDef, tabPath } from '../../nav';
  import PageFrame from '../PageFrame.svelte';
  import Placeholder from '../Placeholder.svelte';
  import { DISCOVER } from './spec';

  let { tab }: { tab: string } = $props();

  const spec = $derived(DISCOVER[tab]);
</script>

<PageFrame page="discover" {tab} tabHref={(t) => tabPath('discover', t)}>
  <Placeholder {spec} pageQuestion={pageDef('discover').question} />
</PageFrame>
