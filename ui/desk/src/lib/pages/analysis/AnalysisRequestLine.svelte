<script lang="ts">
  /**
   * 종목분석 생성 요청(§19.1) 한 줄 — "분석 생성 중 · 대기 N번째" / "분석 생성 중 · 시작 hh:mm" / 실패 사유 + [다시 요청].
   * 문장의 사실(순번·시각·사유·처리 작업 확인 여부)은 서버 값이다(`request.ts`).
   */
  import LoadingNote from '../../widgets/state/LoadingNote.svelte';
  import type { RequestLine } from './request';

  let { line, busy = false, onretry }: { line: RequestLine; busy?: boolean; onretry: () => void } = $props();
</script>

{#if line.kind === 'progress'}
  <span class="req"><LoadingNote verb={line.text} since={line.since} always /></span>
  {#if line.note}<span class="req warn">{line.note}</span>{/if}
{:else if line.kind === 'failed'}
  <span class="req warn" role="status">{line.text}</span>
  {#if line.retry}
    <button type="button" class="retry" onclick={onretry} disabled={busy}>다시 요청</button>
  {/if}
{/if}

<style>
  .req {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .warn {
    color: var(--warn);
  }

  .retry {
    padding: 0 6px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .retry:hover:not(:disabled) {
    border-color: var(--ink3);
  }

  .retry:disabled {
    color: var(--ink3);
  }
</style>
