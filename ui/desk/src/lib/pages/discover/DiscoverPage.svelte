<script lang="ts">
  /**
   * 시장 후보 페이지 — plan/UI.md §5.3 · 계약 §17(단계 4). 후보 · 관심종목 · 검색식·태그 · 셋업(STR-31 §6) 네 서브탭, 국장·미장 같은 깊이.
   * 서브탭마다 필요한 주제만 요구한다(후보 = 그 시장 `ui.discover.v1`, 관심종목 = `ui.watchlist.v1`, 검색식 = `ui.screener.v1`, 셋업 = 요청 때 `ui.setup_screen.v1`).
   */
  import { tabPath } from '../../nav';
  import PageFrame from '../PageFrame.svelte';
  import CandidatesTab from './CandidatesTab.svelte';
  import ScreenerTab from './ScreenerTab.svelte';
  import SetupsTab from './SetupsTab.svelte';
  import WatchTab from './WatchTab.svelte';

  let { tab }: { tab: string } = $props();
</script>

<PageFrame page="discover" {tab} tabHref={(t) => tabPath('discover', t)}>
  {#if tab === 'watch'}
    <WatchTab />
  {:else if tab === 'screener'}
    <ScreenerTab />
  {:else if tab === 'setups'}
    <SetupsTab />
  {:else}
    <CandidatesTab />
  {/if}
</PageFrame>
