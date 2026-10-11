<script lang="ts">
  /**
   * 종목 요약의 "러너 게이트 지금" 줄(정합 5, `ui.runtime_gates.v1`) — 이 종목에서 진입을 기다리는 러너 후보마다, 지금 트리거되면
   * 계획기 게이트 0–5 가 무엇이라 하는지(그 시장 Shadow 계좌 기준 · 혼자 · 중재·주문 전). 위의 계획(참조 계좌 · 중립 축)과 달리
   * 러너 자신의 계좌·축으로 낸 판정이다. 기다리는 러너 후보가 없으면 줄을 그리지 않는다. 누르면 후보 서랍(P-02).
   */
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import { gateLines, gateShort } from '../auto/gates';
  import { GatesNow } from '../auto/gatesNow.svelte';
  import type { GateItem } from '../../data/runtimeGates';

  let { market, symbol }: { market: 'KR' | 'US'; symbol: string } = $props();

  const gates = new GatesNow();
  const beat = $derived(`${market}|${Math.floor(now.ms / 60_000)}`);
  $effect(() => {
    void beat;
    gates.load(market);
  });

  const stamp = (at: string) => kstStamp(at, now.minute);
  const items = $derived(gates.forSymbol(symbol));

  function open(item: GateItem, event: Event) {
    overlays.open('drawer', { type: 'runtimeCandidate', id: item.candidate_id }, { returnFocus: event.currentTarget as HTMLElement });
  }
</script>

{#if items.length}
  <ul class="gates" aria-label="러너 게이트 지금">
    {#each items as item (item.candidate_id)}
      <li>
        <span class="k">러너 게이트 지금</span>
        <button type="button" class="link" class:muted={item.verdict !== 'REFUSED' && item.verdict !== 'PASS'} onclick={(e) => open(item, e)} use:tip={gateLines(item, stamp).join('\n')}>{gateShort(item)}</button>
        <span class="k">{item.at ? `기록 ${stamp(item.at)}` : ''}</span>
      </li>
    {/each}
  </ul>
{/if}

<style>
  .gates {
    margin: 8px 0 0;
    padding: 0;
    list-style: none;
    display: grid;
    gap: 4px;
  }

  li {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 8px;
    font-size: var(--fs-14);
  }

  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .link {
    padding: 0;
    border: 0;
    background: none;
    font: inherit;
    color: var(--ink);
    text-align: left;
    text-decoration: underline;
    text-decoration-color: var(--line2);
    text-underline-offset: 3px;
    cursor: pointer;
    overflow-wrap: anywhere;
  }

  .link:hover,
  .link:focus-visible {
    text-decoration-color: var(--ink2);
  }

  .link.muted {
    color: var(--ink2);
  }
</style>
