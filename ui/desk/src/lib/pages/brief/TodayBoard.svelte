<script lang="ts">
  /**
   * 오늘 보드 — plan/UI.md §5.1. 편집형 고정 배치(이름 붙은 격자 영역, 2026-09-24 대표님 지시로 세션 요약이 맨 위):
   *   세션 요약(넓고 낮게) | 보유 → 시장(한 줄 · 현물 아래 선물 · 국장 지수 아래 시장 폭 · VKOSPI 칸 · 공탐지수 게이지 → 상세
   *   팝오버)[국장 탭: | 수급] → 섹터 강도 | 일정 달력 → 핵심 이벤트(오늘 일정 포함) | 후보 → 시가 갭 예보.
   *   2026-09-27 대표님: 봇 칸 삭제(상단 바가 봇 상태) → 그 자리에 시장별 보유·평가 손익, 수급은 국장 탭에서만 시장과 한 줄,
   *   오늘 일정은 핵심 이벤트로 합치고 그 자리에 작은 달력(날짜 아래 종류 색 점 → 날짜 팝오버).
   *   시장 수준 lake 값(DAT-22)은 따로 구획을 두지 않고 시장판에 싣는다(2026-09-24 대표님).
   * 야간·외부는 국장 종목(토큰화·GDR)만 다루므로 국장 탭에서만 보인다(2026-09-24 대표님).
   * 박스로 가두지 않고 구획마다 위 가는 선과 여백으로 나눈다. 1100px 이하는 한 열(같은 순서).
   * 세션(백엔드 값만)은 야간·외부를 펼칠지만 정한다(board.ts SESSION_RULES).
   * 보드에 필요한 주제가 모두 도착(또는 오류로 확정)하면 골격 보드를 통째로 바꾼다 — 구획마다 골격 → 값으로 커지면 아래 구획이
   * 밀리지만(§11 CLS 0), 새로 들어온 요소는 이동으로 세지 않으므로 요약을 자르지 않고 전문을 보일 수 있다.
   */
  import { desk } from '../../data/client.svelte';
  import type { BriefMarket } from '../../router.svelte';
  import { DEFAULT_RULE, boardAreas, boardBasis } from './board';
  import CandidateZone from './zones/CandidateZone.svelte';
  import EventsTopZone from './zones/EventsTopZone.svelte';
  import ExternalZone from './zones/ExternalZone.svelte';
  import FlowZone from './zones/FlowZone.svelte';
  import GapZone from './zones/GapZone.svelte';
  import HoldingsZone from './zones/HoldingsZone.svelte';
  import MonthZone from './zones/MonthZone.svelte';
  import SectorZone from './zones/SectorZone.svelte';
  import SummaryZone from './zones/SummaryZone.svelte';
  import TempZone from './zones/TempZone.svelte';

  let { market }: { market: BriefMarket } = $props();

  /** 보드가 그리는 주제 — 값이 있거나 오류로 확정되면 도착. */
  const settled = $derived(
    [desk.briefing, desk.sectorFlow, desk.calendar, desk.eventRadar, desk.candidates, desk.indexStrip, desk.safety, desk.marketContext, desk.runtimeAutoKr, desk.runtimeAutoUs].every(
      (t) => t.env !== null || t.kind === 'error',
    ),
  );

  const rule = $derived(desk.safety.env ? boardBasis(desk.safety.env.data.market_session, desk.safety.env.data.blank_reason).rule : DEFAULT_RULE);

  /** 세션 규칙이 접은 야간·외부를 이 화면에서 펼쳤는가. */
  let nightOpen = $state(false);
</script>

{#if settled}
<div class="board" class:kr={market === 'KR'} class:us={market === 'US'}>
  <div class="a-summary" style:--i={0}><SummaryZone {market} /></div>
  <div class="a-side" style:--i={1}><HoldingsZone {market} /></div>
  <div class="a-market" style:--i={2}><TempZone {market} /></div>
  {#if boardAreas(market).includes('flows')}
    <!-- 수급은 국장 원천만(미장 원천 없음) — 국장 탭에서만, 시장과 한 줄(2026-09-27 대표님). -->
    <div class="a-flows" style:--i={3}><FlowZone {market} /></div>
  {/if}
  <div class="a-sectors" style:--i={3}><SectorZone {market} /></div>
  <div class="a-today" style:--i={4}><MonthZone {market} /></div>
  <div class="a-events" style:--i={5}><EventsTopZone {market} /></div>
  <div class="a-cands" style:--i={6}><CandidateZone {market} /></div>
  <div class="a-gap" style:--i={7}><GapZone /></div>
  {#if market === 'KR'}
    <div class="a-night" style:--i={8}>
      <ExternalZone folded={rule.foldNight && !nightOpen} ontoggle={rule.foldNight ? () => (nightOpen = !nightOpen) : undefined} />
    </div>
  {/if}
</div>
{:else}
<div class="board ghost" class:kr={market === 'KR'} class:us={market === 'US'} aria-busy="true" aria-label="브리핑 불러오는 중">
  {#each boardAreas(market) as area (area)}
    <div class="g-{area}" style:grid-area={area}>
      <span class="g-rule"></span>
      <span class="g-line w40"></span>
      <span class="g-line w90"></span>
      <span class="g-line w70"></span>
    </div>
  {/each}
</div>
{/if}

<style>
  .board {
    display: grid;
    grid-template-columns: repeat(12, minmax(0, 1fr));
    /* 세션 요약은 넓고 낮게(9열 — 2026-09-27 대표님), 옆 3열 = 보유. */
    grid-template-areas:
      'summary summary summary summary summary summary summary summary summary side side side'
      'market market market market market market market market market market market market'
      'sectors sectors sectors sectors sectors sectors sectors today today today today today'
      'events events events events events events events cands cands cands cands cands'
      'gap gap gap gap gap . . . . . . .';
    column-gap: 48px;
    row-gap: 44px;
    align-items: start;
    min-width: 0;
  }

  /* 국장 탭 = 시장 | 수급 한 줄(국장만의 원천), 맨 아래 줄에 야간·외부(국장 종목만 다루는 구획). */
  .board.kr {
    grid-template-areas:
      'summary summary summary summary summary summary summary summary summary side side side'
      'market market market market market market flows flows flows flows flows flows'
      'sectors sectors sectors sectors sectors sectors sectors today today today today today'
      'events events events events events events events cands cands cands cands cands'
      'gap gap gap gap gap night night night night night night night';
  }

  .board > div {
    min-width: 0;
  }

  /* 보드가 들어올 때 구획이 차례로 떠오른다(45ms 간격 · 420ms · smooth-out) — transform·opacity 만이라 레이아웃 이동이 없다. */
  .board:not(.ghost) > div {
    animation: rise 420ms var(--ease) both;
    animation-delay: calc(var(--i, 0) * 45ms);
  }

  @keyframes rise {
    from {
      opacity: 0;
      transform: translateY(10px);
    }
  }

  .a-summary {
    grid-area: summary;
  }

  .a-side {
    grid-area: side;
  }

  .a-gap {
    grid-area: gap;
  }

  .a-market {
    grid-area: market;
  }

  .a-flows {
    grid-area: flows;
  }

  .a-night {
    grid-area: night;
  }

  .a-sectors {
    grid-area: sectors;
  }

  .a-today {
    grid-area: today;
  }

  .a-events {
    grid-area: events;
  }

  .a-cands {
    grid-area: cands;
  }

  .ghost > div {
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
    .board:not(.ghost) > div {
      animation: none;
    }
  }

  @media (max-width: 1100px) {
    .board {
      grid-template-columns: minmax(0, 1fr);
      grid-template-areas: 'summary' 'side' 'market' 'sectors' 'today' 'events' 'cands' 'gap';
      row-gap: 36px;
    }

    .board.kr {
      grid-template-areas: 'summary' 'side' 'market' 'flows' 'sectors' 'today' 'events' 'cands' 'gap' 'night';
    }
  }
</style>
