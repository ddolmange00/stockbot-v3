<script lang="ts">
  /**
   * 시스템 › 상태 'AI 선정 사용액' 한 줄(DESK-1101 §4-11 · §4-12, RUN P1-8 — 정민님 2026-11-01 월 $200 · 하루 국장+미장 약 $10): 오늘
   * 선정 사용액 / 하루 한도 · 이번 달 사용액 / 월 한도 · 시장별 마지막 선정 실행. 제 원천(`ui.ai_spend.v1`, 요청 때 읽음)을 스스로 읽고
   * 5분마다 다시 읽는다. 값 · 한도 상태는 서버 그대로(`aiSpend.ts`).
   */
  import { requestRuntime } from '../../data/client.svelte';
  import type { AiSpendData } from '../../data/aiGateOutcome';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import { spendParts } from './aiSpend';

  let data = $state.raw<AiSpendData | null>(null);
  let why = $state<string | null>(null);
  let seq = 0;
  function load() {
    const mine = ++seq;
    void requestRuntime({ kind: 'aiSpend' }).then((outcome) => {
      if (mine !== seq) return;
      if (outcome.kind === 'error') {
        why = 'AI 선정 사용액을 받지 못함';
        return;
      }
      why = null;
      if (outcome.env.schema === 'ui.ai_spend.v1') data = outcome.env.data;
    });
  }
  const slot = $derived(Math.floor(now.minute / 300_000));
  $effect(() => {
    void slot;
    load();
  });
  const parts = $derived(data ? spendParts(data, now.minute) : []);
</script>

<p class="ais" aria-label="AI 선정 사용액">
  <span class="lb">AI 선정</span>
  {#if data}
    {#each parts as p (p.key)}
      <span class="part tnum {p.tone}" use:tip={p.why}>{p.text}</span>
    {/each}
  {:else}
    <span class="part">{why ?? '사용액 받는 중'}</span>
  {/if}
</p>

<style>
  .ais {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 14px;
    margin: 0 0 14px;
    font-size: 13px;
    color: var(--ink2);
  }
  .lb {
    font-weight: 600;
    color: var(--ink);
  }
  .warn {
    color: var(--warn, var(--ink));
  }
  .crit {
    color: var(--down);
    font-weight: 600;
  }
</style>
