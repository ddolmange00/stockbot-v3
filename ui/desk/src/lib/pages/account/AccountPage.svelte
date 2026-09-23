<script lang="ts">
  /** 계좌 페이지 — 단계 0 자리표시(서브탭 질문 · §5 영역 · §13 연결 단계). */
  import { pageDef, tabPath } from '../../nav';
  import PageFrame from '../PageFrame.svelte';
  import Placeholder from '../Placeholder.svelte';
  import { ACCOUNT } from './spec';

  let { tab }: { tab: string } = $props();

  const spec = $derived(ACCOUNT[tab]);
</script>

<PageFrame page="account" {tab} tabHref={(t) => tabPath('account', t)}>
  <Placeholder {spec} pageQuestion={pageDef('account').question} />
</PageFrame>
