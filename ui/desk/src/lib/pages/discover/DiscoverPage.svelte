<script lang="ts">
  /**
   * 시장 후보 페이지 — plan/UI.md §5.3 · 계약 §17(단계 4) · DESK-1018 §3.7 세 목록. 후보 · 워치 · 관심 · 검색식·태그 · 셋업(STR-31 §6) 다섯
   * 서브탭, 국장·미장 같은 깊이. 서브탭마다 필요한 것만 읽는다(후보 = 봇의 오늘 후보 `ui.lists.v1` + 그 시장 발굴 `ui.discover.v1`, 워치 · 관심 =
   * `ui.lists.v1`, 검색식 = `ui.screener.v1`, 셋업 = 요청 때 `ui.setup_screen.v1`). 옛 관심종목 탭(은퇴한 legacy `ui.watchlist.v1`)은 관심 탭이 대신한다.
   */
  import { tabPath } from '../../nav';
  import PageFrame from '../PageFrame.svelte';
  import CandidatesTab from './CandidatesTab.svelte';
  import ScreenerTab from './ScreenerTab.svelte';
  import SetupsTab from './SetupsTab.svelte';
  import BotListTab from './BotListTab.svelte';
  import InterestTab from './InterestTab.svelte';

  let { tab }: { tab: string } = $props();
</script>

<PageFrame page="discover" {tab} tabHref={(t) => tabPath('discover', t)}>
  {#if tab === 'watch'}
    <InterestTab />
  {:else if tab === 'botwatch'}
    <BotListTab kind="WATCH" />
  {:else if tab === 'screener'}
    <ScreenerTab />
  {:else if tab === 'setups'}
    <SetupsTab />
  {:else}
    <CandidatesTab />
  {/if}
</PageFrame>
