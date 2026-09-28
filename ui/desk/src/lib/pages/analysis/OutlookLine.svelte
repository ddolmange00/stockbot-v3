<script lang="ts">
  /**
   * 종목 종합 전망 한 줄(§19.2) — 시장 후보 카드 · 종목 빠른 보기. 네 결론(패턴 · 시나리오 · 관점 · 꿀종목)을 서버 코드 그대로 사전으로
   * 옮겨 잇고, AI 요약이 이미 있으면 첫 문장을 덧붙인다. 여기서는 요약을 요청하지 않는다(종목분석 종합 탭이 요청한다).
   */
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import { OutlookTracker } from './outlook.svelte';
  import { outlookOneLine } from './outlookView';

  let { market, symbol }: { market: 'KR' | 'US'; symbol: string } = $props();

  const t = new OutlookTracker(false);
  $effect(() => {
    t.set(market, symbol);
  });
  $effect(() => () => t.stop());

  const d = $derived(t.data);
  const first = $derived.by(() => {
    const p = d?.summary.status === 'READY' ? d.summary.paragraphs[0] : null;
    return p?.sentences[0]?.text ?? null;
  });
</script>

<div class="line">
  {#if d}
    <p class="one" use:tip={d.basis?.last_trade_date ? `일봉 ${d.basis.last_trade_date} 종가 기준 · 러너와 같은 판정 함수` : null}>
      <span class="k">종합 전망</span>
      {outlookOneLine(d)}
    </p>
    {#if first}<p class="ai">{first} <span class="k">AI 해설</span></p>{/if}
  {:else if t.error}
    <p class="k">종합 전망을 받지 못함 — {t.error.message}</p>
  {:else}
    <SkLines lines={2} />
  {/if}
</div>

<style>
  .line {
    display: grid;
    gap: 2px;
    min-width: 0;
    /* 두 줄 자리를 먼저 잡는다 — 전망이 도착해도 아래 구획이 밀리지 않게(§11 레이아웃 이동 0). */
    min-height: 4.8em;
    align-content: start;
  }

  .one,
  .ai {
    font-size: var(--fs-13);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .ai {
    color: var(--ink2);
  }

  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
    margin-right: 6px;
  }
</style>
