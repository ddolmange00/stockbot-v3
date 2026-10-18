<script lang="ts">
  /**
   * 종목분석 머리의 ♥(C10 관심 목록) — 누르면 넣기 / 빼기 한 번(서버 `ui.interest_list.v1`), 옆 [관심 목록] = 드로어(순서 · 메모).
   * 목록을 못 읽으면 있는지 모르므로 누를 수 없고 사유를 툴팁에 둔다. 관심은 주문을 내지 않는다(알림 ④ · 수집 대상).
   */
  import { onMount } from 'svelte';
  import { listed, marketItems } from '../data/interestList';
  import { interestList as il } from './interest.svelte';
  import { overlays } from './overlay.svelte';
  import { tip } from './tooltip.svelte';

  let { market, symbol }: { market: 'KR' | 'US'; symbol: string } = $props();

  const inList = $derived(listed(il.data, market, symbol));
  const item = $derived(marketItems(il.data, market).find((i) => i.symbol === symbol) ?? null);
  const why = $derived(
    il.data === null
      ? (il.note ?? '관심 목록 불러오는 중')
      : inList === null
        ? `관심 목록 기록을 읽지 못해 있는지 확인 못 함 — ${il.data.ledger.blank_reason ?? ''}`
        : item
          ? `관심 ${item.rank}번째${item.note ? ` · ${item.note}` : ''} — 누르면 뺌`
          : '관심에 넣기 — 알림 ④ 와 수집 대상에 들어감(주문 없음)',
  );

  function toggle() {
    if (inList === null) return;
    if (inList) void il.send({ command: 'INTEREST_REMOVE', market, symbol });
    else void il.send({ command: 'INTEREST_ADD', market, symbol });
  }

  onMount(() => {
    void il.load();
  });
</script>

<span class="interest">
  <button
    type="button"
    class="heart"
    class:on={inList === true}
    aria-pressed={inList === true}
    aria-label={inList ? `${symbol} 관심에서 빼기` : `${symbol} 관심에 넣기`}
    disabled={inList === null || il.busy !== null}
    onclick={toggle}
    use:tip={why}
  >{inList ? '♥' : '♡'}</button>
  <button
    type="button"
    class="list"
    onclick={(e) => overlays.open('drawer', { type: 'interest', market, symbol }, { returnFocus: e.currentTarget as HTMLElement })}
  >관심 목록</button>
  {#if il.note && il.data !== null}<span class="note" use:tip={il.note}>쓰기 실패</span>{/if}
</span>

<style>
  .interest {
    display: inline-flex;
    align-items: baseline;
    gap: 6px;
  }

  .heart {
    font-size: var(--fs-16, 16px);
    line-height: 1;
    color: var(--ink2);
  }

  .heart.on {
    color: var(--ink);
  }

  .heart:disabled {
    color: var(--ink3);
  }

  .list {
    font-size: var(--fs-12);
    color: var(--ink2);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .note {
    font-size: var(--fs-12);
    color: var(--ink2);
  }
</style>
