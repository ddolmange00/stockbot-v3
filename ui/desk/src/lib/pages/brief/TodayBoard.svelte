<script lang="ts">
  /**
   * 오늘 보드 — plan/UI.md §5.1. 편집형 고정 배치(이름 붙은 격자 영역, 2026-09-24 대표님 지시로 세션 요약이 맨 위):
   *   세션 요약(넓고 낮게) | 보유 → 시장(한 줄 · 현물 아래 선물 · 국장 지수 아래 시장 폭 · VKOSPI 칸 · 공탐지수 게이지 → 상세
   *   팝오버)[국장 탭: | 수급] → 섹터 강도 | 일정 달력 → 핵심 이벤트(오늘 일정 포함) | 후보 → 시가 갭 예보.
   *   2026-09-27 대표님: 봇 칸 삭제(상단 바가 봇 상태) → 그 자리에 시장별 보유·평가 손익, 수급은 국장 탭에서만 시장과 한 줄,
   *   오늘 일정은 핵심 이벤트로 합치고 그 자리에 작은 달력(날짜 아래 종류 색 점 → 날짜 팝오버).
   *   시장 수준 lake 값(DAT-22)은 따로 구획을 두지 않고 시장판에 싣는다(2026-09-24 대표님).
   * 야간·외부는 국장 종목(토큰화)만 다루므로 국장 탭에서만 보인다(2026-09-24 대표님).
   * 박스로 가두지 않고 구획마다 위 가는 선과 여백으로 나눈다. 1100px 이하는 한 열(같은 순서).
   * 세션(백엔드 값만)은 야간·외부를 펼칠지만 정한다(board.ts SESSION_RULES).
   * 보드에 필요한 주제가 모두 도착(또는 오류로 확정)하면 골격 보드를 통째로 바꾼다 — 구획마다 골격 → 값으로 커지면 아래 구획이
   * 밀리지만(§11 CLS 0), 새로 들어온 요소는 이동으로 세지 않으므로 요약을 자르지 않고 전문을 보일 수 있다.
   */
  import { desk } from '../../data/client.svelte';
  import type { BriefMarket } from '../../router.svelte';
  import { DEFAULT_RULE, boardAreas, boardBasis, boardColumns } from './board';
  import BriefLead from './BriefLead.svelte';
  import CandidateZone from './zones/CandidateZone.svelte';
  import EventsTopZone from './zones/EventsTopZone.svelte';
  import ExternalZone from './zones/ExternalZone.svelte';
  import FlowZone from './zones/FlowZone.svelte';
  import GapZone from './zones/GapZone.svelte';
  import HoldingsZone from './zones/HoldingsZone.svelte';
  import MonthZone from './zones/MonthZone.svelte';
  import MapZone from './zones/MapZone.svelte';
  import SummaryZone from './zones/SummaryZone.svelte';
  import TempZone from './zones/TempZone.svelte';

  let { market }: { market: BriefMarket } = $props();

  /** 보드가 그리는 주제 — 값이 있거나 오류로 확정되면 도착. */
  const settled = $derived(
    [desk.briefing, desk.sectorFlow, desk.calendar, desk.eventRadar, desk.candidates, desk.indexStrip, desk.marketSession, desk.marketContext, desk.runtimeAutoKr, desk.runtimeAutoUs].every(
      (t) => t.env !== null || t.kind === 'error',
    ),
  );

  const rule = $derived(desk.marketSession.env ? boardBasis(desk.marketSession.env.data).rule : DEFAULT_RULE);

  /** 폰(≤760px, TERDIEN 시안 PhoneBrief): 세션 요약 문단은 접어 두고 첫 줄 요약 · 시장부터 — [펼치기]로 연다. */
  const phoneQuery = window.matchMedia('(max-width: 760px)');
  let phone = $state(phoneQuery.matches);
  $effect(() => {
    const on = (e: MediaQueryListEvent) => (phone = e.matches);
    phoneQuery.addEventListener('change', on);
    return () => phoneQuery.removeEventListener('change', on);
  });
  let summaryOpen = $state(false);

  /** 세션 규칙이 접은 야간·외부를 이 화면에서 펼쳤는가. */
  let nightOpen = $state(false);
  const cols = $derived(boardColumns(market));
  /** 좁은 화면 한 열의 순서(= 등장 순서). */
  const order = $derived(boardAreas(market));
</script>

<BriefLead {market} />
{#if settled}
<div class="board" class:kr={market === 'KR'} class:us={market === 'US'}>
  <div class="col main">{#each cols.top.main as area (area)}{@render zone(area)}{/each}</div>
  <div class="col side">{#each cols.top.side as area (area)}{@render zone(area)}{/each}</div>
  <div class="col band">{#each cols.band as area (area)}{@render zone(area)}{/each}</div>
  <div class="col main">{#each cols.bottom.main as area (area)}{@render zone(area)}{/each}</div>
  <div class="col side">{#each cols.bottom.side as area (area)}{@render zone(area)}{/each}</div>
</div>
{:else}
<div class="board ghost" class:kr={market === 'KR'} class:us={market === 'US'} aria-busy="true" aria-label="브리핑 불러오는 중">
  {#each [[cols.top.main, 'main'], [cols.top.side, 'side'], [cols.band, 'band'], [cols.bottom.main, 'main'], [cols.bottom.side, 'side']] as [col, kind], c (c)}
    <div class="col {kind}">
      {#each col as area (area)}
        <div class="g-{area}" style:order={order.indexOf(area)}>
          <span class="g-rule"></span>
          <span class="g-line w40"></span>
          <span class="g-line w90"></span>
          <span class="g-line w70"></span>
        </div>
      {/each}
    </div>
  {/each}
</div>
{/if}

{#snippet zone(area: string)}
  <div class="z a-{area}" style:--i={order.indexOf(area)} style:order={order.indexOf(area)}>
    {#if area === 'summary'}<SummaryZone {market} folded={phone && !summaryOpen} ontoggle={phone ? () => (summaryOpen = !summaryOpen) : undefined} />
    {:else if area === 'side'}<HoldingsZone {market} />
    {:else if area === 'market'}<TempZone {market} />
    {:else if area === 'flows'}<FlowZone {market} />
    {:else if area === 'sectors'}<MapZone {market} />
    {:else if area === 'today'}<MonthZone {market} />
    {:else if area === 'events'}<EventsTopZone {market} />
    {:else if area === 'cands'}<CandidateZone {market} />
    {:else if area === 'gap'}<GapZone />
    {:else if area === 'night'}<ExternalZone folded={rule.foldNight && !nightOpen} ontoggle={rule.foldNight ? () => (nightOpen = !nightOpen) : undefined} />
    {/if}
  </div>
{/snippet}

<style>
  /* 넓은 화면 = 두 열(왼쪽 8 · 오른쪽 4, 크립토 데스크와 같은 결) — 열마다 따로 쌓여 짧은 칸 아래가 비지 않는다. */
  .board {
    display: grid;
    grid-template-columns: minmax(0, 8fr) minmax(0, 4fr);
    gap: 0 40px;
    align-items: start;
    min-width: 0;
  }

  .col.band {
    grid-column: 1 / -1;
  }

  .col {
    display: flex;
    flex-direction: column;
    gap: 0;
    min-width: 0;
  }

  .col > div {
    min-width: 0;
  }

  /* 보드가 들어올 때 구획이 차례로 올라온다(45ms 간격 · 420ms) — 위치만 움직여, 애니메이션이 멈춘 탭에서도 내용은 처음부터 보인다. */
  .board:not(.ghost) .z {
    animation: rise var(--dur-rise) var(--ease) both;
    animation-delay: calc(var(--i, 0) * var(--stagger));
  }

  @keyframes rise {
    from {
      transform: translateY(var(--rise-y));
    }
  }

  .ghost .col > div {
    display: grid;
    gap: 12px;
    align-content: start;
    min-height: 120px;
  }

  .g-rule {
    display: block;
    height: 1px;
    background: var(--line);
    margin-bottom: 8px;
  }

  .g-line {
    display: block;
    height: 12px;
    border-radius: 2px;
    background: linear-gradient(100deg, var(--s2) 30%, var(--s3) 50%, var(--s2) 70%);
    background-size: 220% 100%;
    animation: sweep 1.2s var(--ease) 1 both;
  }

  .w40 {
    width: 40%;
  }

  .w70 {
    width: 70%;
  }

  .w90 {
    width: 90%;
  }

  @keyframes sweep {
    from {
      background-position: 120% 0;
    }
    to {
      background-position: -20% 0;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .g-line,
    .board:not(.ghost) .z {
      animation: none;
    }
  }

  /* 좁은 화면 = 한 열 — 두 열 상자를 풀고(contents) 구획마다 정한 순서(boardAreas)로 쌓는다.
     구획은 전폭으로 늘인다(stretch): 구획(.zone)은 container-type: inline-size 라 내용으로 폭을 잡지 않으므로,
     넓은 화면용 align-items: start 가 남으면 열 방향 flex 에서 폭이 0 으로 줄어 글이 한 자씩 세로로 선다. */
  @media (max-width: 1100px) {
    .board {
      display: flex;
      flex-direction: column;
      align-items: stretch;
      gap: 0;
    }

    .col {
      display: contents;
    }
  }
</style>
