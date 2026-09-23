<script lang="ts">
  /**
   * T4 세션 칩 — plan/UI.md §4.2. ui.safety.v1 `market_session`(워커 quote_poll 의 세션 phase 원문)만 쓴다.
   * STALE 이거나 값이 없으면 "세션 미상" + 사유. 시간표로 세션을 추정하지 않는다.
   * 사유는 마우스 올림·키보드 포커스 모두에서 툴팁으로 보인다. 누르면 시계 KST ↔ ET(§4.2 T4 클릭).
   * 칸 폭은 고정 — 골격 → 값으로 바뀌어도 옆 칸이 움직이지 않는다(§4.6).
   */
  import { desk } from '../data/client.svelte';
  import { describeError } from '../data/protocol';
  import { kstStamp, sessionLabel } from '../format';
  import { now } from '../now.svelte';
  import Skeleton from '../widgets/state/Skeleton.svelte';
  import { prefs } from './prefs.svelte';
  import { tip } from './tooltip.svelte';

  const safety = $derived(desk.safety);

  const view = $derived.by(() => {
    const d = safety.env?.data;
    if (!d) return null;
    const s = d.market_session;
    if (s === null) {
      return { kr: null, us: null, text: `세션 미상 — ${d.blank_reason ?? '사유 미제공(market_session null)'}` };
    }
    const stamp = s.as_of ? ` · 기준 ${kstStamp(s.as_of, now.ms)}` : '';
    if (s.status === 'STALE' || (s.kr_phase === null && s.us_phase === null)) {
      return { kr: null, us: null, text: `세션 미상 — ${s.blank_reason ?? '사유 미제공'}${s.status ? ` · ${s.status}` : ''}${stamp}` };
    }
    return {
      kr: s.kr_phase === null ? '—' : sessionLabel('KR', s.kr_phase),
      us: s.us_phase === null ? '—' : sessionLabel('US', s.us_phase),
      text: `백엔드 세션 · 국장 ${s.kr_phase ?? '미상'} · 미장 ${s.us_phase ?? '미상'}${s.status ? ` · ${s.status}` : ''}${stamp}${s.blank_reason ? ` · ${s.blank_reason}` : ''}`,
    };
  });

  const tipText = $derived(
    view?.text ?? (safety.kind === 'error' ? `안전 조회 실패 — ${describeError(safety.error)}` : '세션 불러오는 중'),
  );
  const label = $derived(
    view === null
      ? safety.kind === 'error'
        ? '세션 — 안전 조회 실패'
        : '세션 불러오는 중'
      : view.kr === null
        ? '세션 미상'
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
    {#if safety.kind === 'error'}
      <span class="one">세션 —</span>
    {:else}
      <Skeleton width="56px" height="10px" />
      <Skeleton width="48px" height="10px" />
    {/if}
  {:else if view.kr === null}
    <span class="one">세션 미상</span>
  {:else}
    <span class="ln"><span class="k">국장</span>{' '}{view.kr}</span>
    <span class="ln"><span class="k">미장</span>{' '}{view.us}</span>
  {/if}
</button>

<style>
  .chip {
    display: inline-grid;
    align-content: center;
    gap: 2px;
    width: 84px;
    height: 32px;
    padding: 0 6px;
    border: 1px solid var(--line);
    border-radius: var(--r-chip);
    overflow: hidden;
    text-align: left;
    transition: background var(--dur-hover) var(--ease);
  }

  .chip:hover {
    background: var(--s2);
  }

  .chip.unknown {
    border-style: dashed;
    color: var(--ink3);
  }

  .ln,
  .one {
    font: 500 var(--fs-12) / 1.15 var(--f-sans);
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .one {
    color: var(--ink3);
  }

  .k {
    color: var(--ink3);
  }
</style>
