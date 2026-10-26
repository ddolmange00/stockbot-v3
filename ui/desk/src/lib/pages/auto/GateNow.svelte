<script lang="ts">
  /**
   * 러너 게이트 지금(정합 5, `ui.runtime_gates.v1`) — 후보 서랍(P-02)의 한 구획: 이 후보가 지금 트리거되면 러너 계획기 게이트 0–5 가
   * 무엇이라 하는지(그 시장 기본(모의) 계좌 기준 · 혼자 · 중재·주문 전). 서버 판정을 사전 말로 옮기고 원문·크기 숫자를 그대로 보인다 —
   * 다시 판정하지 않는다. 진입을 기다리는 후보만 판정되므로 주문 중·보유·종결 후보는 "없음"이 아니라 "판정 대상 아님"으로 말한다.
   */
  import { describeError } from '../../data/protocol';
  import type { RuntimeMarket } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import { gateLines, gateShort, previewMeta } from './gates';
  import { GatesNow } from './gatesNow.svelte';
  import { viewport } from '../../shell/viewport.svelte';

  let { market, candidateId }: { market: RuntimeMarket; candidateId: string } = $props();

  const gates = new GatesNow();
  const beat = $derived(`${market}|${Math.floor(now.ms / 60_000)}`);
  $effect(() => {
    void beat;
    gates.load(market);
  });

  const stamp = (at: string) => kstStamp(at, now.minute);
  const item = $derived(gates.of(candidateId));
  /** 폰(정민님 10-26 — 화면에 개발 글자 금지): 계획기 원문(영문 조건 · 나노초 시각) 줄은 판정 줄의 툴팁으로만, 나머지 줄은 그대로. */
  const RAW = /^(계획기 )?원문 — /;
  const lines = $derived(item ? gateLines(item, stamp) : []);
  const shown = $derived(viewport.narrow ? lines.filter((l) => !RAW.test(l)) : lines);
  const rawTip = $derived(viewport.narrow ? lines.filter((l) => RAW.test(l)).join('\n') || null : null);
</script>

<h3>러너 게이트 지금 <span class="dim">지금 트리거되면 · 혼자 · 중재·주문 전</span></h3>
{#if gates.error}
  <p class="dim">러너 게이트 미리보기를 읽지 못함 — {describeError(gates.error)}</p>
{:else if !gates.data}
  <p class="dim">읽는 중</p>
{:else if !gates.data.preview}
  <p class="dim">{gates.data.blank_reason ?? '러너 게이트 미리보기 기준 기록 없음'}</p>
{:else if !item}
  <p class="dim">판정 대상 아님 — 러너는 진입을 기다리는 후보(셋업 대기 · 관찰)만 미리 본다 · {previewMeta(gates.data, stamp)}</p>
{:else}
  <p class="verdict" class:muted={item.verdict !== 'REFUSED' && item.verdict !== 'PASS'} use:tip={rawTip}>{gateShort(item)}</p>
  <ul class="lines">
    {#each shown as line, i (i)}
      <li>{line}</li>
    {/each}
  </ul>
  <p class="dim">{previewMeta(gates.data, stamp)}</p>
{/if}

<style>
  h3 {
    margin: 18px 0 8px;
    padding-top: 12px;
    border-top: 1px solid var(--line);
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
  }

  h3 .dim {
    margin-left: 6px;
    font-weight: 400;
  }

  .dim {
    color: var(--ink3);
    font-size: var(--fs-13);
    overflow-wrap: anywhere;
  }

  .verdict {
    margin: 0 0 6px;
    font-size: var(--fs-14);
    font-weight: 500;
    color: var(--ink);
  }

  .verdict.muted {
    color: var(--ink2);
  }

  .lines {
    margin: 0 0 6px;
    padding: 0;
    list-style: none;
    display: grid;
    gap: 4px;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }
</style>
