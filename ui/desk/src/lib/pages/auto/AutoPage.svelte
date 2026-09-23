<script lang="ts">
  /** 자동매매 페이지 — 단계 0 자리표시(서브탭 질문 · §5 영역 · §13 연결 단계). */
  import { pageDef, tabPath } from '../../nav';
  import PageFrame from '../PageFrame.svelte';
  import Placeholder from '../Placeholder.svelte';
  import { AUTO } from './spec';

  let { tab }: { tab: string } = $props();

  const spec = $derived(AUTO[tab]);
</script>

<PageFrame page="auto" {tab} tabHref={(t) => tabPath('auto', t)}>
  <Placeholder {spec} pageQuestion={pageDef('auto').question} />
</PageFrame>
