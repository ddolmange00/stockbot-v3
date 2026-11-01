<script lang="ts">
  /**
   * 주문 창의 한 줄(정민님 10-19: 모든 줄이 같은 모양 — "빈공간 두지말고") — 이름 · 가격(직접) + ▲▼ 한 호가 · 수량 · ×. 무효 줄의
   * 수량은 읽기만(로트 전부). ▲▼ 는 서버 호가 단위 표가 있을 때만(없으면 꺼짐 + 그 까닭), × 는 지울 수 없으면 꺼짐.
   */
  import { tip } from '../../shell/tooltip.svelte';

  let {
    label,
    tone,
    price,
    qty,
    qtyReadonly = false,
    onprice,
    onqty = () => {},
    onstep = null,
    stepWhy = null,
    downOff = false,
    ondel = null,
    note = null,
  }: {
    label: string;
    tone: 'buy' | 'stop' | 'tp' | 'inval' | 'plain';
    price: string;
    qty: string;
    qtyReadonly?: boolean;
    onprice: (text: string) => void;
    onqty?: (text: string) => void;
    /** 한 호가 올림(1) · 내림(-1) — 없으면 ▲▼ 꺼짐. */
    onstep?: ((dir: 1 | -1) => void) | null;
    stepWhy?: string | null;
    /** ▼ 만 꺼짐(보유 손절이 바닥에 닿음). */
    downOff?: boolean;
    ondel?: (() => void) | null;
    /** 줄 밑 한 줄(서버 값 — 그 줄에서 나가면 손익). */
    note?: string | null;
  } = $props();
</script>

<div class="row">
  <span class="lab {tone}">{label}</span>
  <input class="tnum" inputmode="decimal" aria-label="{label} 가격" value={price} oninput={(e) => onprice(e.currentTarget.value)} />
  <span class="spin" use:tip={onstep ? null : stepWhy}>
    <button type="button" aria-label="{label} 한 호가 올림" disabled={!onstep} onclick={() => onstep?.(1)}>▲</button>
    <button type="button" aria-label="{label} 한 호가 내림" disabled={!onstep || downOff} onclick={() => onstep?.(-1)}>▼</button>
  </span>
  <span class="qty">
    <input class="tnum" inputmode="numeric" aria-label="{label} 수량" value={qty} readonly={qtyReadonly} oninput={(e) => onqty(e.currentTarget.value)} /><span aria-hidden="true">주</span>
  </span>
  <button type="button" class="del" aria-label="{label} 지우기" disabled={!ondel} onclick={() => ondel?.()}>×</button>
</div>
{#if note}<p class="note tnum">{note}</p>{/if}

<style>
  .row {
    display: grid;
    grid-template-columns: 3.4em minmax(0, 1fr) 18px 70px 26px;
    gap: 5px;
    align-items: center;
  }

  .note {
    margin: -3px 0 0;
    padding-left: calc(3.4em + 5px);
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .lab {
    font-size: var(--fs-12);
    font-weight: 600;
    white-space: nowrap;
  }

  .buy,
  .tp {
    color: var(--up);
  }

  .stop {
    color: var(--down);
  }

  .inval,
  .plain {
    color: var(--ink2);
  }

  input {
    min-width: 0;
    box-sizing: border-box;
    height: 34px;
    border: 1px solid var(--line2);
    border-radius: 6px;
    padding: 0 8px;
    background: transparent;
    color: var(--ink);
    text-align: right;
    font-family: var(--f-mono);
    font-size: var(--fs-14);
  }

  input[readonly] {
    color: var(--ink2);
    background: var(--s2);
  }

  .spin {
    display: grid;
    grid-template-rows: 1fr 1fr;
    height: 34px;
    border: 1px solid var(--line2);
    border-radius: 5px;
    overflow: hidden;
  }

  .spin button {
    border: 0;
    background: transparent;
    font-size: var(--fs-12);
    line-height: 1;
    color: var(--ink2);
    cursor: pointer;
  }

  .spin button + button {
    border-top: 1px solid var(--line);
  }

  .qty {
    position: relative;
  }

  .qty input {
    width: 100%;
    padding-right: 22px;
  }

  .qty span {
    position: absolute;
    right: 7px;
    top: 9px;
    font-size: var(--fs-11, 11px);
    color: var(--ink3);
  }

  .del {
    height: 26px;
    width: 26px;
    border: 0;
    border-radius: 5px;
    background: transparent;
    color: var(--ink3);
    font-size: 15px;
    cursor: pointer;
  }

  button:disabled {
    cursor: not-allowed;
    opacity: 0.35;
  }

  button:focus-visible,
  input:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 1px;
  }

  /* 폰(≤ 760px, 2026-10-26): 입력 44px · 16px(확대 안 되게), ▲▼ 는 나란히 두 칸(한 칸 36 × 44), × 는 36 × 44. 동작은 그대로. */
  @media (max-width: 760px) {
    .row {
      grid-template-columns: 3.4em minmax(0, 1fr) 72px 76px 36px;
      gap: 6px;
    }

    .lab {
      font-size: 14px;
    }

    .note {
      padding-left: calc(3.4em + 6px);
      font-size: 13px;
    }

    input {
      height: 44px;
      font-size: 16px;
    }

    .spin {
      grid-template-rows: none;
      grid-template-columns: 1fr 1fr;
      height: 44px;
    }

    .spin button {
      font-size: 13px;
    }

    .spin button + button {
      border-top: 0;
      border-left: 1px solid var(--line);
    }

    .qty span {
      top: 50%;
      transform: translateY(-50%);
      font-size: 13px;
    }

    .del {
      width: 36px;
      height: 44px;
      font-size: 18px;
    }
  }
</style>
