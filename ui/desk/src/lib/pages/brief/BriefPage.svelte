<script lang="ts">
  /**
   * 브리핑 — plan/UI.md §5.1 "오늘 시장은 어떤가, 무엇을 봐야 하나". 머리줄(시장 선택 · 세션 · 기준일) + 서브탭 6(2026-10-21 정보구조 v2):
   * 오늘(단계별 보드 — 장전 · 장중 · 장마감은 고른 시장의 세션이 정하는 단계, TodayBoard. 지난 세션 리포트는 2026-10-21 뺐다) · 시장 지도(보기 지도 ·
   * 흐름 — 옛 흐름·회전 탭은 2026-10-21 이 탭의 흐름 보기로 합침) · 관계망 · 파생(DESK-1101 §5-3 — K200 옵션 · 야간선물 · VKOSPI, 매크로에서
   * 옮김) · 매크로 · 캘린더(옛 '캘린더·매크로'를 나눔) · 이벤트.
   * 선택한 시장(`?m=` — 국장·미장, 통합 없음 2026-10-12)은 브리핑 서브탭이 함께 쓰고 화면이 거른다(요청은 다시 보내지 않는다, §15).
   * 시장 지도 · 관계망도 브리핑 시장을 따른다(v2 2단계 — 제 시장 선택을 그리지 않고 atlasSelection.market 을 맞춘다).
   * 페이지가 열려 있는 동안 §15 주제를 Worker 에 요구한다(떠나면 요구 끝 — 마지막 값은 남는다). 봇 요약(ui.automation.v1)은 보드에서
   * 빠졌고(2026-09-27 — 봇 상태는 상단 바), 보유 칸이 러너 원천 두 시장(ui.runtime_auto.v1 KR·US)을 읽는다.
   */
  import { demandTopics, desk } from '../../data/client.svelte';
  import { BRIEF_TOPICS, type DemandTopicId } from '../../data/protocol';
  import { tabPath } from '../../nav';
  import { router } from '../../router.svelte';
  import PageFrame from '../PageFrame.svelte';
  import BriefHeader from './BriefHeader.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import TodayBoard from './TodayBoard.svelte';
  import { boardBasis, sessionMarket } from './board';

  // 기본 서브탭(오늘 보드)만 첫 화면 묶음에 — 나머지 탭은 처음 그릴 때 받는다(§11 초기 JS 250KB,
  // 2026-10-11 이벤트 표·상세가 붙으며 예산을 넘던 것). 한 번 받은 모듈은 다시 받지 않는다(import 캐시).
  const MARKET_TABS = {
    calendar: () => import('./CalendarTab.svelte'),
    events: () => import('./EventsTab.svelte'),
  } as const;
  const loadMap = () => import('../atlas/MapTab.svelte');
  const loadGraph = () => import('../atlas/focus/RelationFocus.svelte');
  const loadMacro = () => import('./MacroPanel.svelte');
  // 파생(DESK-1101 §5-3) — K200 옵션 · 야간선물 · VKOSPI 의 정본(매크로에서 옮김).
  const loadDeriv = () => import('./DerivTab.svelte');

  let { tab }: { tab: string } = $props();

  // 시장 지도 칸(C)은 보고 있는 시장의 장중 지도만 받는다(국장 ≈ 2,700 종목 행 — 다른 시장 것은 탭을 바꿀 때).
  const TOPICS: readonly DemandTopicId[] = $derived([
    ...BRIEF_TOPICS.filter((t) => t !== 'automation'),
    'runtimeAutoKr',
    'runtimeAutoUs',
    router.briefMarket === 'KR' ? 'atlasIntradayKr' : 'atlasIntradayUs',
  ]);
  $effect(() => demandTopics('brief-page', TOPICS));
  // 주소에 시장이 없으면 백엔드 세션이 한 번 고른다(국장 장전~장후 → 국장, 야간 → 미장 — 통합 없음, 2026-10-12).
  $effect(() => router.followSession(sessionMarket(boardBasis(desk.marketSession.env?.data ?? null))));
</script>

{#snippet failed(e: unknown)}
  <p class="err">탭을 불러오지 못함 — {e instanceof Error ? e.message : String(e)}</p>
{/snippet}

<PageFrame page="brief" {tab} tabHref={(t) => tabPath('brief', t)}>
  {#snippet lead()}<BriefHeader />{/snippet}
  {#if tab === 'calendar' || tab === 'events'}
    {#await MARKET_TABS[tab]()}
      <SkLines lines={10} />
    {:then mod}
      <mod.default market={router.briefMarket} />
    {:catch e}
      {@render failed(e)}
    {/await}
  {:else if tab === 'map'}
    {#await loadMap()}
      <SkLines lines={10} />
    {:then mod}
      <!-- 시장 지도 = 보기 둘(지도 · 흐름 — 로테이션 히트맵 · 분기 펀드는 흐름의 표시 전환). 시장 = 브리핑 시장. -->
      <mod.default market={router.briefMarket} />
    {:catch e}
      {@render failed(e)}
    {/await}
  {:else if tab === 'graph'}
    {#await loadGraph()}
      <SkLines lines={10} />
    {:then mod}
      <mod.default market={router.briefMarket} />
    {:catch e}
      {@render failed(e)}
    {/await}
  {:else if tab === 'deriv'}
    {#await loadDeriv()}
      <SkLines lines={10} />
    {:then mod}
      <mod.default />
    {:catch e}
      {@render failed(e)}
    {/await}
  {:else if tab === 'macro'}
    {#await loadMacro()}
      <SkLines lines={10} />
    {:then mod}
      <mod.default />
    {:catch e}
      {@render failed(e)}
    {/await}
  {:else}
    <!-- 오늘 = 단계별 보드(TodayBoard — 지금 세션 값만). -->
    <TodayBoard market={router.briefMarket} />
  {/if}
</PageFrame>

<style>
  .err {
    font-size: var(--fs-13);
    color: var(--ink2);
  }
</style>
