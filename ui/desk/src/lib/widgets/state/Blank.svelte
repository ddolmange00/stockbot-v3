<script lang="ts">
  /** 비어 있음 — 백엔드 `blank_reason` 원문(+ 다음 갱신 예정, 있을 때). 사유가 없으면 없다고 적는다(§4.6). */
  import { NO_REASON } from '../../blank';

  let { reason, next = null, compact = false }: { reason: string | null; next?: string | null; compact?: boolean } = $props();
</script>

<p class="blank" class:compact>
  <span class="tag">비어 있음</span>
  <span class="why">{reason ?? NO_REASON}</span>
  {#if next}<span class="next">다음 갱신 {next}</span>{/if}
</p>

<style>
  .blank {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 8px;
    color: var(--ink2);
    font-size: var(--fs-14);
    line-height: 1.5;
  }

  .compact {
    font-size: var(--fs-13);
  }

  .tag {
    flex: none;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .next {
    color: var(--ink3);
    font-size: var(--fs-12);
  }
</style>
