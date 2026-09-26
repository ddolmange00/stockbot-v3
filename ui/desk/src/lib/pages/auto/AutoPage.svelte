<script lang="ts">
  /**
   * 자동매매 — plan/UI.md §5.2. 국장·미장 = 단계 2(§16 러너 원천, 같은 배치·같은 깊이), 포트폴리오 · 복기·검증 = 단계 5 자리표시.
   */
  import { pageDef, tabPath } from '../../nav';
  import PageFrame from '../PageFrame.svelte';
  import Placeholder from '../Placeholder.svelte';
  import MarketDesk from './MarketDesk.svelte';
  import { AUTO } from './spec';

  let { tab }: { tab: string } = $props();

  const spec = $derived(AUTO[tab]);
</script>

<PageFrame page="auto" {tab} tabHref={(t) => tabPath('auto', t)}>
  {#if tab === 'kr' || tab === 'us'}
    {#key tab}
      <MarketDesk market={tab === 'kr' ? 'KR' : 'US'} />
    {/key}
  {:else}
    <Placeholder {spec} pageQuestion={pageDef('auto').question} />
  {/if}
</PageFrame>
