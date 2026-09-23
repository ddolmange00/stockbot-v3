<script lang="ts">
  /** 브리핑 페이지 — 단계 0 자리표시(서브탭 질문 · §5 영역 · §13 연결 단계). */
  import { pageDef, tabPath } from '../../nav';
  import PageFrame from '../PageFrame.svelte';
  import Placeholder from '../Placeholder.svelte';
  import { BRIEF } from './spec';

  let { tab }: { tab: string } = $props();

  const spec = $derived(BRIEF[tab]);
</script>

<PageFrame page="brief" {tab} tabHref={(t) => tabPath('brief', t)}>
  <Placeholder {spec} pageQuestion={pageDef('brief').question} />
</PageFrame>
