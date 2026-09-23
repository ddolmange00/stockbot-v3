<script lang="ts">
  /** 시스템 페이지 — 단계 0 자리표시(서브탭 질문 · §5 영역 · §13 연결 단계). */
  import { pageDef, tabPath } from '../../nav';
  import PageFrame from '../PageFrame.svelte';
  import Placeholder from '../Placeholder.svelte';
  import { SYSTEM } from './spec';

  let { tab }: { tab: string } = $props();

  const spec = $derived(SYSTEM[tab]);
</script>

<PageFrame page="system" {tab} tabHref={(t) => tabPath('system', t)}>
  <Placeholder {spec} pageQuestion={pageDef('system').question} />
</PageFrame>
