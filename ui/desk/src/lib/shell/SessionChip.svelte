<script lang="ts">
  /**
   * T4 세션 칩 — plan/UI.md §4.2. 세션 풀이는 session.ts(ui.market_session.v1 — 서버가 거래소 달력으로 계산한 값만, 시간표 추정 없음).
   * 사유는 마우스 올림·키보드 포커스 모두에서 툴팁으로 보인다. 누르면 시계 KST ↔ ET(§4.2 T4 클릭).
   * 칸 폭은 고정 — 골격 → 값으로 바뀌어도 옆 칸이 움직이지 않는다(§4.6).
   */
  import { desk } from '../data/client.svelte';
  import { describeError } from '../data/protocol';
  import { now } from '../now.svelte';
  import Skeleton from '../widgets/state/Skeleton.svelte';
  import { prefs } from './prefs.svelte';
  import { sessionView } from './session';
  import { tip } from './tooltip.svelte';

  const session = $derived(desk.marketSession);

  const view = $derived.by(() => {
    const d = session.env?.data;
    return d ? sessionView(d, now.ms) : null;
  });

  const tipText = $derived(
    view?.text ?? (session.kind === 'error' ? `세션 조회 실패 — ${describeError(session.error)}` : '세션 불러오는 중'),
  );
  const label = $derived(
    view === null
      ? session.kind === 'error'
        ? '세션 — 조회 실패'
        : '세션 불러오는 중'
      : view.kr === null
        ? '세션 판정 불가'
        : `세션 국장 ${view.kr} · 미장 ${view.us}`,
  );
</script>

<button
  type="button"
  class="chip"
  class:unknown={view !== null && view.kr === null}
  use:tip={tipText}
  onclick={() => prefs.toggleClockZone()}
  aria-label="{label}. 누르면 시계 {prefs.clockZone === 'KST' ? 'ET' : 'KST'}로 전환"
>
  {#if view === null}
    {#if session.kind === 'error'}
      <span class="one">세션 —</span>
    {:else}
      <Skeleton width="96px" height="10px" />
    {/if}
  {:else if view.kr === null}
    <span class="one">세션 판정 불가</span>
  {:else}
    <!-- 한 줄(2026-10-11 D5) — 두 시장이 같으면 "국장·미장 휴장", 다르면 "국장 정규 · 미장 휴장". -->
    {#if view.kr === view.us}
      <span class="ln"><span class="k">국장·미장</span>{' '}{view.kr}</span>
    {:else}
      <span class="ln"><span class="k">국장</span>{' '}{view.kr}<span class="k"> · 미장</span>{' '}{view.us}</span>
    {/if}
  {/if}
</button>

<style>
  /* 시안 .chip — 옅은 면 위 12px 한 줄(세션은 서버 값 그대로). 폭은 내용(최대 200px) — 골격 폭 96px. */
  .chip {
    display: inline-grid;
    align-content: center;
    max-width: 200px;
    min-width: 56px;
    height: 22px;
    padding: 0 7px;
    border-radius: var(--r-chip);
    background: var(--s2);
    overflow: hidden;
    text-align: left;
    transition: background var(--dur-hover) var(--ease);
  }

  .chip:hover {
    background: var(--s3);
  }

  .chip.unknown {
    color: var(--ink3);
  }

  .ln,
  .one {
    font: 400 var(--fs-12) / 1.15 var(--f-sans);
    color: var(--ink2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .ln {
    color: var(--ink);
  }

  .one {
    color: var(--ink3);
  }

  .k {
    color: var(--ink3);
  }
</style>
