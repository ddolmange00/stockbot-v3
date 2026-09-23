<script lang="ts">
  /**
   * 오늘 보드 — plan/UI.md §5.1. 12열 배치 A–J(폭 표 그대로) · 1100px 이하 6열 · 760px 이하 한 열.
   * 칸 순서·접힘은 board.ts 의 세션 표(백엔드 market_session 원문으로만 고름 — §15 매핑, 모르면 기본 순서).
   * 칸마다 §15 조회 모델을 그리고, 값이 오기 전에는 최종 모양의 골격(400ms 뒤 한 번 쓸기). 구획 상태는 칸 머리 한 줄.
   */
  import { desk } from '../../data/client.svelte';
  import { describeError } from '../../data/protocol';
  import type { BriefMarket } from '../../router.svelte';
  import { DEFAULT_RULE, boardBasis, resolveBoard, type BoardBasis, type ZoneId } from './board';
  import BotZone from './zones/BotZone.svelte';
  import CandidateZone from './zones/CandidateZone.svelte';
  import EventsTopZone from './zones/EventsTopZone.svelte';
  import ExternalZone from './zones/ExternalZone.svelte';
  import FlowZone from './zones/FlowZone.svelte';
  import GapZone from './zones/GapZone.svelte';
  import ScheduleZone from './zones/ScheduleZone.svelte';
  import SectorZone from './zones/SectorZone.svelte';
  import SummaryZone from './zones/SummaryZone.svelte';
  import TempZone from './zones/TempZone.svelte';

  let { market }: { market: BriefMarket } = $props();

  const basis = $derived.by((): BoardBasis => {
    const safety = desk.safety;
    if (safety.env) return boardBasis(safety.env.data.market_session, safety.env.data.blank_reason);
    const why = safety.kind === 'error' ? `안전 조회 실패 — ${describeError(safety.error)}` : '세션 불러오는 중';
    return { key: null, rule: DEFAULT_RULE, why };
  });
  const layout = $derived(resolveBoard(basis.rule));

  /** 접힌 칸 중 펼쳐 둔 것(이 화면에서만). */
  let unfolded = $state<ZoneId[]>([]);

  function toggle(id: ZoneId) {
    unfolded = unfolded.includes(id) ? unfolded.filter((z) => z !== id) : [...unfolded, id];
  }
</script>

<div class="today">
  <p class="layout-basis"><span class="k">배치</span> <b>{basis.rule.label}</b> <span class="why">{basis.why}</span></p>

  <div class="board">
    {#each layout.cells as c (c.id)}
      <div class="cell" style:--lg={c.lg} style:--md={c.md}>
        {@render zone(c.id, undefined, undefined)}
      </div>
    {/each}
  </div>

  {#if layout.folded.length}
    <div class="folded">
      {#each layout.folded as id (id)}
        {@render zone(id, !unfolded.includes(id), () => toggle(id))}
      {/each}
    </div>
  {/if}
</div>

{#snippet zone(id: ZoneId, folded: boolean | undefined, ontoggle: (() => void) | undefined)}
  {#if id === 'A'}
    <TempZone {market} {folded} {ontoggle} />
  {:else if id === 'B'}
    <GapZone {folded} {ontoggle} />
  {:else if id === 'C'}
    <SectorZone {market} {folded} {ontoggle} />
  {:else if id === 'D'}
    <FlowZone {market} {folded} {ontoggle} />
  {:else if id === 'E'}
    <ScheduleZone {market} {folded} {ontoggle} />
  {:else if id === 'F'}
    <EventsTopZone {market} {folded} {ontoggle} />
  {:else if id === 'G'}
    <BotZone {market} {folded} {ontoggle} />
  {:else if id === 'H'}
    <CandidateZone {market} {folded} {ontoggle} />
  {:else if id === 'I'}
    <SummaryZone {folded} {ontoggle} />
  {:else if id === 'J'}
    <ExternalZone {folded} {ontoggle} />
  {/if}
{/snippet}

<style>
  .today {
    display: grid;
    gap: 12px;
    min-width: 0;
  }

  .layout-basis {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 8px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .layout-basis .k {
    color: var(--ink3);
  }

  .layout-basis b {
    font-weight: 600;
    color: var(--ink);
  }

  .layout-basis .why {
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .board {
    display: grid;
    grid-template-columns: repeat(12, minmax(0, 1fr));
    gap: var(--gutter);
  }

  .cell {
    grid-column: span var(--lg);
    min-width: 0;
  }

  .folded {
    display: grid;
    gap: 8px;
  }

  @media (max-width: 1100px) {
    .board {
      grid-template-columns: repeat(6, minmax(0, 1fr));
    }

    .cell {
      grid-column: span var(--md);
    }
  }

  @media (max-width: 760px) {
    .board {
      grid-template-columns: minmax(0, 1fr);
    }

    .cell {
      grid-column: auto;
    }
  }
</style>
