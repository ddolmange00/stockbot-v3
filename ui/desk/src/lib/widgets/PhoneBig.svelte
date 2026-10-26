<script lang="ts">
  /**
   * 폰 화면의 큰 숫자 하나(화면당 하나 — 10-27 폰 시안 ← Finvest 잔고): 이름 위 · 큰 숫자(소수 자리는 흐리게) · 단위, 아래 작은 한 줄.
   * 숫자는 이미 화면 말로 만든 글자를 받는다(반올림 · 단위 변환 없음).
   */
  import type { Snippet } from 'svelte';

  let {
    label,
    value,
    unit = null,
    tone = null,
    sub = null,
    children,
  }: {
    label: string;
    value: string;
    unit?: string | null;
    tone?: 'up' | 'down' | null;
    sub?: string | null;
    /** 숫자 아래 놓을 것(알약 · 작은 단추). */
    children?: Snippet;
  } = $props();
  const parts = $derived.by(() => {
    const m = /^(.*\d)(\.\d+)$/.exec(value);
    return m ? { main: m[1], frac: m[2] } : { main: value, frac: '' };
  });
</script>

<div class="ph-big">
  <span class="k">{label}</span>
  <span class="v tnum" class:up={tone === 'up'} class:down={tone === 'down'}
    >{parts.main}{#if parts.frac}<span class="frac">{parts.frac}</span>{/if}{#if unit}<small>{unit}</small>{/if}</span
  >
  {#if sub}<span class="sub">{sub}</span>{/if}
  {#if children}<div class="after">{@render children()}</div>{/if}
</div>

<style>
  .ph-big {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 16px 0 12px;
    min-width: 0;
  }

  .k {
    font-size: 13px;
    color: var(--ink3);
  }

  .v {
    font-size: 34px;
    font-weight: 700;
    line-height: 1.15;
    letter-spacing: -0.02em;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .v.up {
    color: var(--up);
  }

  .v.down {
    color: var(--down);
  }

  .frac {
    color: var(--ink3);
    font-size: 0.72em;
    font-weight: 600;
  }

  .v small {
    margin-left: 6px;
    font-size: 15px;
    font-weight: 400;
    letter-spacing: 0;
    color: var(--ink2);
  }

  .sub {
    font-size: 13px;
    color: var(--ink3);
  }

  .after {
    margin-top: 8px;
  }
</style>
