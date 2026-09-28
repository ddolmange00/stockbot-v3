<script lang="ts">
  /**
   * 요청 시나리오 — 봇 후보가 아닌 종목도 [시나리오 보기]를 누르면 분석용 시나리오를 받아 보인다(봇 후보 아님 · 주문 권한 없음).
   * 계약 = `GET /api/v1/scenario?market=&instrument=` → `ui.scenario_request.v1`(§17.1). 그리기는 시장 후보 정보 카드와 같은
   * ScenarioRequestView — 성립·불성립·미달 조건은 서버 값만 쓴다.
   */
  import { tip } from '../../shell/tooltip.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import { DetailQuery } from '../discover/detail.svelte';
  import ScenarioRequestView from '../discover/ScenarioRequestView.svelte';

  let { market, symbol }: { market: 'KR' | 'US'; symbol: string } = $props();

  const q = new DetailQuery<{ kind: 'scenario'; market: 'KR' | 'US'; symbol: string }>();
  let asked = $state<string | null>(null);
  const key = $derived(`${market}:${symbol}`);
  const req = $derived({ kind: 'scenario' as const, market, symbol });

  $effect(() => {
    // 다른 종목으로 가면 다시 누를 때까지 요청하지 않는다.
    if (asked !== null && asked !== key) {
      asked = null;
      q.set(null);
    }
  });

  function ask() {
    asked = key;
    q.set(req);
    if (q.state.env || q.state.error) q.reload(req);
  }

  const s = $derived(q.state.env?.data ?? null);
</script>

<div class="od">
  {#if asked === null}
    <button type="button" class="ask" onclick={ask}>시나리오 보기</button>
    <span class="note">분석용 계산 — 봇 후보가 아님</span>
  {:else if s}
    <p class="note"><span use:tip={s.read_only.note}>분석용 · 봇 후보 아님 · 주문 없음</span></p>
    <ScenarioRequestView {s} {market} />
  {:else if q.state.error}
    <ErrorState error={q.state.error} pending={q.state.pending} onretry={ask} compact />
  {:else}
    <div class="wide"><SkLines lines={3} label="시나리오" verb="계산 중" /></div>
  {/if}
</div>

<style>
  .od {
    display: grid;
    gap: 8px;
    justify-items: start;
    min-width: 0;
  }

  .od > :global(.srv) {
    width: 100%;
  }

  .wide {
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
</style>
