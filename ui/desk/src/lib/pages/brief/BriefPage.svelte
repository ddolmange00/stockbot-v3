<script lang="ts">
  /**
   * 브리핑 — plan/UI.md §5.1 "오늘 시장은 어떤가, 무엇을 봐야 하나". 머리줄(시장 선택 · 세션 · 기준일) + 서브탭 4.
   * 선택한 시장(`?m=`)은 네 서브탭이 함께 쓰고 화면이 거른다(요청은 다시 보내지 않는다, §15).
   * 페이지가 열려 있는 동안 §15 주제를 Worker 에 요구한다(떠나면 요구 끝 — 마지막 값은 남는다). 봇 요약(ui.automation.v1)은 보드에서
   * 빠졌고(2026-09-27 — 봇 상태는 상단 바), 보유 칸이 러너 원천 두 시장(ui.runtime_auto.v1 KR·US)을 읽는다.
   */
  import { demandTopics } from '../../data/client.svelte';
  import { BRIEF_TOPICS, type DemandTopicId } from '../../data/protocol';
  import { tabPath } from '../../nav';
  import { router } from '../../router.svelte';
  import PageFrame from '../PageFrame.svelte';
  import BriefHeader from './BriefHeader.svelte';
  import CalendarTab from './CalendarTab.svelte';
  import EventsTab from './EventsTab.svelte';
  import ReportsTab from './ReportsTab.svelte';
  import TodayBoard from './TodayBoard.svelte';

  let { tab }: { tab: string } = $props();

  const TOPICS: readonly DemandTopicId[] = [...BRIEF_TOPICS.filter((t) => t !== 'automation'), 'runtimeAutoKr', 'runtimeAutoUs'];
  $effect(() => demandTopics('brief-page', TOPICS));
</script>

<PageFrame page="brief" {tab} tabHref={(t) => tabPath('brief', t)}>
  {#snippet lead()}<BriefHeader />{/snippet}
  {#if tab === 'calendar'}
    <CalendarTab market={router.briefMarket} />
  {:else if tab === 'events'}
    <EventsTab market={router.briefMarket} />
  {:else if tab === 'reports'}
    <ReportsTab market={router.briefMarket} />
  {:else}
    <TodayBoard market={router.briefMarket} />
  {/if}
</PageFrame>
