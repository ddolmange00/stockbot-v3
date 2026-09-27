<script lang="ts">
  /**
   * 계약 공백 — §4.6(2026-09-27 대표님 "주의 문구가 사방에 너무 많아"): 흐린 짧은 한 줄 "○ 〈필드〉 없음", 사유 전문
   * "아직 생산자 없음 · 〈사유〉"는 빈 원 표지(Mark)를 올리거나 누르거나 포커스하면. 0·"-" 로 채우지 않는다. 상자 없음.
   * `compact` = 좁은 칸용 작은 글씨.
   */
  import Mark from './Mark.svelte';

  let { field, reason, compact = false }: { field: string; reason: string; compact?: boolean } = $props();
</script>

<p class="gap" class:compact>
  <Mark tone="muted" label={field} reason="아직 생산자 없음 · {reason}" />
  <span>{field} 없음</span>
  <span class="visually-hidden">(계약 공백)</span>
</p>

<style>
  .gap {
    display: flex;
    align-items: center;
    gap: 4px;
    font-size: var(--fs-13);
    line-height: 1.55;
    color: var(--ink3);
  }

  .compact {
    font-size: var(--fs-12);
  }
</style>
