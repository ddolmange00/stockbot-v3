<script lang="ts">
  /** 미지원 — 회색 칩 "미지원 · 〈시장〉 — 〈사유〉"(§4.6, §8 패리티 표와 같은 문구). */
  let { market, reason }: { market: string; reason: string } = $props();
</script>

<span class="unsup"><span class="tag">미지원</span> · {market} — {reason}</span>

<style>
  .unsup {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 0 4px;
    font-size: var(--fs-12);
    line-height: 1.5;
    color: var(--ink2);
    background: var(--s2);
    border-radius: var(--r-chip);
    padding: 2px 8px;
  }

  .tag {
    color: var(--ink3);
  }
</style>
