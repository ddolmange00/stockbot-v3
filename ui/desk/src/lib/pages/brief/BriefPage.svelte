<script lang="ts">
  /**
   * 브리핑 — plan/UI.md §5.1 "오늘 시장은 어떤가, 무엇을 봐야 하나". 머리줄(시장 선택 · 세션 · 기준일) + 서브탭 7(2026-10-21 정보구조 v2):
   * 오늘(옛 오늘 보드 위 + 세션 리포트 아래 — 장전 · 장중 · 장마감 단계 전환은 v2 2단계) · 시장 지도 · 관계망 · 흐름·회전(옛 지도·자료실) ·
   * 매크로 · 캘린더(옛 '캘린더·매크로'를 나눔) · 이벤트.
   * 선택한 시장(`?m=` — 국장·미장, 통합 없음 2026-10-12)은 브리핑 서브탭이 함께 쓰고 화면이 거른다(요청은 다시 보내지 않는다, §15).
   * 시장 지도 · 관계망 · 흐름·회전은 제 시장 선택(atlasSelection)을 아직 따로 가진다 — 브리핑 시장과 잇는 일은 v2 2단계.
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

  // 기본 서브탭(오늘 보드)만 첫 화면 묶음에 — 나머지 탭과 오늘 아래 세션 리포트는 처음 그릴 때 받는다(§11 초기 JS 250KB,
  // 2026-10-11 이벤트 표·상세가 붙으며 예산을 넘던 것). 한 번 받은 모듈은 다시 받지 않는다(import 캐시).
  const MARKET_TABS = {
    calendar: () => import('./CalendarTab.svelte'),
    events: () => import('./EventsTab.svelte'),
    reports: () => import('./ReportsTab.svelte'),
  } as const;
  const loadMap = () => import('../atlas/MapTab.svelte');
  const loadGraph = () => import('../atlas/focus/RelationFocus.svelte');
  const loadMacro = () => import('./MacroPanel.svelte');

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
  {:else if tab === 'map' || tab === 'flow'}
    {#await loadMap()}
      <SkLines lines={10} />
    {:then mod}
      <!-- 시장 지도 = 트리맵, 흐름·회전 = 흐름 지도 · 섹터 로테이션(옛 시장 지도 서브탭의 보기 셋을 둘로 나눔). -->
      {#key tab}
        <mod.default views={tab === 'map' ? ['map'] : ['flow', 'rotation']} />
      {/key}
    {:catch e}
      {@render failed(e)}
    {/await}
  {:else if tab === 'graph'}
    {#await loadGraph()}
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
    <div class="today">
      <TodayBoard market={router.briefMarket} />
      <!-- 옛 세션 리포트 탭(합침 — 장전 · 장중 · 장마감 배치는 v2 2단계). -->
      {#await MARKET_TABS.reports()}
        <SkLines lines={6} />
      {:then mod}
        <section id="brief-reports" aria-label="세션 리포트">
          <mod.default market={router.briefMarket} />
        </section>
      {:catch e}
        {@render failed(e)}
      {/await}
    </div>
  {/if}
</PageFrame>

<style>
  .today {
    display: grid;
    gap: var(--sp-24);
    min-width: 0;
  }

  .err {
    font-size: var(--fs-13);
    color: var(--ink2);
  }
</style>
