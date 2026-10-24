<script lang="ts">
  /**
   * 브리핑 첫 줄(TERDIEN 시안 BRIEF §1-5 "요약 맨 위") — 서버 값만 잇는다: 세션(ui.market_session.v1 → board.ts 매핑) · 대표 지수 등락
   * (ui.index_strip.v1). 시안의 "반도체 주도 · 시가 갭 예보 적중 · 외국인 3일 연속 순매수" 같은 결론 문장은 생산자가 싣지 않으므로
   * (규칙이 조립한 문장은 서버가 보내지 않는다 — data/briefing.ts) 지어내지 않는다.
   */
  import { desk } from '../../data/client.svelte';
  import { changeShown, type IndexItem } from '../../data/contracts';
  import { direction, pct } from '../../format';
  import type { BriefMarket } from '../../router.svelte';
  import { boardBasis } from './board';

  let { market }: { market: BriefMarket } = $props();

  const KEYS: Record<BriefMarket, readonly string[]> = {
    KR: ['KOSPI', 'KOSDAQ', 'USDKRW'],
    US: ['US_SPY', 'US_QQQ', 'VIX'],
  };

  const session = $derived.by(() => {
    const ms = desk.marketSession.env?.data ?? null;
    if (!ms) return null;
    const b = boardBasis(ms);
    return b.key === null ? null : b.rule.label;
  });

  const items = $derived.by(() => {
    const all = desk.indexStrip.env?.data.items ?? [];
    return KEYS[market]
      .map((k) => all.find((it) => it.key === k))
      .filter((it): it is IndexItem => it !== undefined && it.change_pct !== null && changeShown(it));
  });
</script>

{#if session || items.length}
  <p class="ds-lead">
    {#if session}{session}{/if}
    {#each items as it, i (it.key)}{#if session || i > 0}<span class="sep" aria-hidden="true">{' · '}</span>{/if}{it.label}{' '}<span class="mono {direction(it.change_pct) ?? ''}">{pct(it.change_pct ?? 0)}</span>{/each}
  </p>
{/if}

<style>
  .ds-lead {
    margin: 0;
  }

  .sep {
    color: var(--ink3);
  }

  .mono {
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
  }
</style>
