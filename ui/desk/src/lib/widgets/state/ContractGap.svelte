<script lang="ts">
  /**
   * 계약 공백 — "〈필드〉: 아직 생산자 없음 — 〈사유〉"(§4.6). 0·"-" 로 채우지 않는다. 상자 없이 흐린 한 줄(2026-09-24 대표님
   * "박스에 쳐박아놔서") — 앞의 빈 원이 "값이 아니라 공백"임을 표시한다. `compact` = 좁은 칸용 작은 글씨.
   */
  let { field, reason, compact = false }: { field: string; reason: string; compact?: boolean } = $props();
</script>

<p class="gap" class:compact>
  <span class="mk" aria-hidden="true"></span>
  <span><b>{field}</b> — 아직 생산자 없음 · {reason}</span>
  <span class="visually-hidden">(계약 공백)</span>
</p>

<style>
  .gap {
    display: flex;
    align-items: baseline;
    gap: 8px;
    font-size: var(--fs-13);
    line-height: 1.55;
    color: var(--ink3);
  }

  .compact {
    font-size: var(--fs-12);
  }

  .mk {
    flex: none;
    width: 7px;
    height: 7px;
    border: 1px solid var(--ink3);
    border-radius: 50%;
    transform: translateY(-1px);
  }

  b {
    font-weight: 500;
    color: var(--ink2);
  }
</style>
