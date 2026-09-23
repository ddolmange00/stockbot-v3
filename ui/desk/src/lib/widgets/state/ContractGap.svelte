<script lang="ts">
  /** 계약 공백 — 점선 칸 "계약 공백 · 〈필드〉 생산자 없음 — 〈사유〉"(§4.6). 0·"-" 로 채우지 않는다. */
  let { field, reason }: { field: string; reason: string } = $props();
</script>

<p class="gap">
  <span class="tag">계약 공백</span>
  <span><b>{field}</b> 생산자 없음 — {reason}</span>
</p>

<style>
  .gap {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 8px;
    padding: 8px 12px;
    font-size: var(--fs-14);
    border: 1px dashed var(--line2);
    border-radius: var(--r-chip);
    color: var(--ink2);
  }

  .tag {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  b {
    font-weight: 600;
    color: var(--ink);
  }
</style>
