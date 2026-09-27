<script lang="ts">
  /**
   * 요청 시나리오 — 봇 후보가 아닌 종목도 [시나리오 보기]를 누르면 분석용 시나리오를 받아 보인다(봇 후보 아님 · 주문 권한 없음).
   * 계약 = `GET /api/v1/scenario?market=&instrument=`(후보 화면 작업이 구현) — 경로가 아직 없으면(404 · FIXTURE 골든 없음)
   * "시나리오 계산 준비 중" 한 줄. 카드는 러너 시나리오 카드와 같은 모양(ScenarioCard)으로 그린다.
   */
  import type { ScenarioEnvelope } from '../../data/instrument';
  import { describeError } from '../../data/protocol';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import { InstrumentQuery } from './query.svelte';
  import ScenarioCard from './ScenarioCard.svelte';
  import SourceNote from './SourceNote.svelte';
  import { kstShort } from './view';

  let { market, symbol }: { market: 'KR' | 'US'; symbol: string } = $props();

  const q = new InstrumentQuery<{ kind: 'scenario'; market: 'KR' | 'US'; symbol: string }>();
  let asked = $state<string | null>(null);
  const key = $derived(`${market}:${symbol}`);

  $effect(() => {
    // 다른 종목으로 가면 다시 누를 때까지 요청하지 않는다.
    if (asked !== null && asked !== key) {
      asked = null;
      q.set(null);
    }
  });

  function ask() {
    asked = key;
    q.set({ kind: 'scenario', market, symbol });
    if (q.state.env || q.state.error) q.reload({ kind: 'scenario', market, symbol });
  }

  const env = $derived(q.state.env as ScenarioEnvelope | null);
  const notReady = $derived(q.state.error !== null && (q.state.error.kind === 'not_found' || q.state.error.status === 404 || q.state.error.status === 501));
</script>

<div class="od">
  {#if asked === null}
    <button type="button" class="ask" onclick={ask}>시나리오 보기</button>
    <span class="note">분석용 계산 — 봇 후보가 아님</span>
  {:else if q.state.pending && !env}
    <Skeleton width="100%" height="64px" />
  {:else if notReady}
    <p class="note">시나리오 계산 준비 중</p>
  {:else if q.state.error}
    <p class="note">시나리오를 받지 못함 — {describeError(q.state.error)} <button type="button" class="again" onclick={ask}>다시</button></p>
  {:else if env}
    <p class="note">
      분석용 · 봇 후보 아님{env.data.computed_at ? ` · 계산 ${kstShort(env.data.computed_at)}` : ''}
      <SourceNote lines={[env.data.authority ? `권한 ${env.data.authority}` : null, `스키마 ${env.schema}`]} />
    </p>
    {#each env.data.cards as card (card.slot)}
      <ScenarioCard {card} gaps={[]} />
    {:else}
      <p class="note">{env.data.blank_reason ?? '시나리오 없음 — 사유 미제공'}</p>
    {/each}
  {/if}
</div>

<style>
  .od {
    display: grid;
    gap: 8px;
    justify-items: start;
    min-width: 0;
  }

  .od > :global(article) {
    width: 100%;
  }

  .ask {
    padding: 5px 12px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink);
    background: var(--s1);
  }

  .ask:hover {
    background: var(--s2);
  }

  .note {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .again {
    margin-left: 6px;
    text-decoration: underline;
    color: var(--ink2);
  }
</style>
