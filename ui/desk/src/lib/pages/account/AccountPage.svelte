<script lang="ts">
  /**
   * 계좌 — plan/UI.md §5.5 · §16. [국장 · 미장] 토글(합산은 환율 생산자가 없어 계약 공백).
   * Toss 실계좌 칸 — Rust 표면에 조회 모델이 없어 서버가 선언한 계약 공백 줄. Shadow 가상 장부(러너 장부)는 2026-09-26 대표님
   * 결정으로 자동매매 · 포트폴리오로 옮겼다(실계좌 숫자와 섞지 않는다).
   */
  import { demandTopics, desk } from '../../data/client.svelte';
  import type { RuntimeTopicId } from '../../data/protocol';
  import type { RuntimeMarket } from '../../data/runtime';
  import { router } from '../../router.svelte';
  import { tabPath } from '../../nav';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import PageFrame from '../PageFrame.svelte';
  import Section from '../auto/Section.svelte';
  import { MARKET_WORD, sourceLine } from '../auto/view';

  let { tab }: { tab: string } = $props();

  let market = $state<RuntimeMarket>('KR');
  const topicId = $derived<RuntimeTopicId>(market === 'KR' ? 'runtimeAccountKr' : 'runtimeAccountUs');
  $effect(() => demandTopics('account-page', [topicId]));
  const topic = $derived(market === 'KR' ? desk.runtimeAccountKr : desk.runtimeAccountUs);

  const GAP_LABEL: Record<string, string> = {
    broker_account: 'Toss 실계좌(평가 · 예수금 · 보유)',
    combined: '국장·미장 합산',
    growth_curve: '성장 곡선(입금 보정 NAV)',
    plan_compliance: '계획 준수',
  };
</script>

<PageFrame page="account" {tab} tabHref={(t) => tabPath('account', t)}>
  <div class="page">
    <div class="toggle" role="group" aria-label="시장">
      {#each ['KR', 'US'] as const as m (m)}
        <button type="button" class="chip" aria-pressed={market === m} onclick={() => (market = m)}>{MARKET_WORD[m]}</button>
      {/each}
      <button type="button" class="chip" aria-disabled="true" use:tip={'국장·미장 합산은 환율 생산자가 없어 싣지 않음'}>합산</button>
    </div>

    <TopicBody state={topic} topic={topicId}>
      {#snippet skeleton()}<SkLines lines={8} />{/snippet}
      {#snippet children(env)}
        {@const d = env.data}
        {@const src = sourceLine(d.runtime_source)}
        <p class="source tone-{src.tone}" use:tip={src.tip}>{MARKET_WORD[market]} 러너 원천 · {src.text}</p>

        <Section id="acct-broker" eyebrow="AC" title="브로커 실계좌">
          <div class="gaps">
            {#each d.gaps.filter((g) => g.field === 'broker_account' || g.field === 'combined' || (tab === 'holdings' && g.field === 'growth_curve') || (tab === 'plan' && g.field === 'plan_compliance')) as g (g.field)}
              <ContractGap field={GAP_LABEL[g.field] ?? g.field} reason={g.reason} compact />
            {/each}
          </div>
          <p class="moved">Shadow 가상 장부(러너 장부 — 브로커 계좌 아님 · 주문 없음)는 <a href={router.href(tabPath('auto', 'portfolio'))}>자동매매 · 포트폴리오</a>에 있습니다.</p>
        </Section>
      {/snippet}
    </TopicBody>
  </div>
</PageFrame>

<style>
  .page {
    display: grid;
    gap: var(--sp-24);
    min-width: 0;
  }

  .toggle {
    display: flex;
    gap: 6px;
  }

  .chip {
    font-size: var(--fs-13);
    color: var(--ink2);
    background: none;
    border: 1px solid var(--line);
    border-radius: 999px;
    padding: 4px 12px;
    cursor: pointer;
  }

  .chip[aria-pressed='true'] {
    color: var(--ink);
    border-color: var(--ink2);
  }

  .chip[aria-disabled='true'] {
    color: var(--ink3);
    cursor: not-allowed;
  }

  .source {
    margin-bottom: 16px;
    font-size: var(--fs-14);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .source.tone-warn {
    color: var(--warn);
  }

  .gaps {
    display: grid;
    gap: 2px;
    margin-bottom: 24px;
  }

  .moved {
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .moved a {
    color: var(--ink2);
  }
</style>
