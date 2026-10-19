<script lang="ts">
  /**
   * 필터 칩 — 켜고 끄는 단추(aria-pressed). 켜짐은 색만이 아니라 체크 표지로도 보인다(체크 자리는 늘 잡혀 있어 폭이 변하지 않음).
   * `pending` 이면 어휘(칩 값)가 응답에서 와야 하는 필터의 자리 — 응답 전(점선, 누를 수 없음).
   */
  let {
    label,
    pressed = false,
    ontoggle,
    pending = false,
  }: { label: string; pressed?: boolean; ontoggle?: () => void; pending?: boolean } = $props();
</script>

{#if pending}
  <span class="chip pending">{label} · 응답 대기</span>
{:else}
  <button type="button" class="chip" aria-pressed={pressed} onclick={ontoggle}><span class="mark" aria-hidden="true">✓</span>{label}</button>
{/if}

<style>
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 26px;
    padding: 0 10px 0 6px;
    border: 1px solid transparent;
    border-radius: var(--r-ctl);
    background: var(--s2);
    font-size: 12.5px;
    color: var(--ink2);
    white-space: nowrap;
    transition:
      background var(--dur-hover) var(--ease),
      color var(--dur-hover) var(--ease);
  }

  .mark {
    width: 12px;
    font-size: var(--fs-12);
    line-height: 1;
    visibility: hidden;
  }

  button.chip:hover {
    background: var(--s2);
    color: var(--ink);
  }

  .chip[aria-pressed='true'] {
    color: var(--ink);
    background: var(--s1);
    border-color: var(--line2);
    font-weight: 600;
  }

  .chip[aria-pressed='true'] .mark {
    visibility: visible;
  }

  .pending {
    padding: 0 10px;
    border-color: var(--line2);
    border-style: dashed;
    background: none;
    color: var(--ink3);
  }
</style>
