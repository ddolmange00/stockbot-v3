<script lang="ts">
  /**
   * 빈 구획 한 줄 — 2026-10-11 대표님 승인 D1(plan/UI.md §25): 페이지 맨 위가 사유 전문을 한 번 말하면, 같은 원인으로 빈 구획은
   * 제자리에서 빈 원 + 짧은 말 한 줄만("러너 준비 안 됨"). 서버 사유 원문은 빈 원을 올리거나 누르거나 포커스하면(Mark).
   * `short` 가 없으면(원인이 그 구획만의 것) 지금처럼 "〈무엇〉 — 〈사유〉" 전문을 보인다.
   */
  import { NO_REASON } from '../../blank';
  import Mark from './Mark.svelte';

  let { what, reason, short = null }: { what: string; reason: string | null; short?: string | null } = $props();

  const why = $derived(reason ?? NO_REASON);
</script>

{#if short}
  <p class="absent"><Mark tone="muted" label={what} reason={why} text={short} /></p>
{:else}
  <p class="full">{what} — {why}</p>
{/if}

<style>
  .absent {
    display: flex;
    align-items: center;
    min-height: 22px;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .full {
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }
</style>
