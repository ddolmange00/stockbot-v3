<script lang="ts">
  /**
   * 자동매매 › 셋업 · 섹터 · 보유 상한(TERDIEN v2 시안 V2AutoSetups, 2026-10-21) — 섹터별 보유 종목 수 · 평가 비중은 `ui.portfolio_risk.v1`
   * `sectors[]`(러너 Shadow 장부, 요청 때 읽음) 그대로. 상한 값 · 주문 대기 · 열린 후보의 섹터는 서버가 싣지 않는다 — 러너 계획기는
   * 상한을 미진입 조건 `SECTOR_HOLD_CAP{sector,held}` 로만 내보낸다(3ae9824ca). 그래서 칸(빈 자리 · n/5)을 그리지 않고, 그 조건으로
   * 보류된 후보 이름만 미진입 기록(`no_trade.by_candidate` 의 빠진 조건)에서 옮긴다. 화면이 상한을 세거나 판정하지 않는다.
   */
  import { requestRuntime } from '../../data/client.svelte';
  import type { PortfolioRiskEnvelope } from '../../data/portfolioRisk';
  import type { FetchError } from '../../data/protocol';
  import type { NoTradeLatest, RuntimeMarket } from '../../data/runtime';
  import { tip } from '../../shell/tooltip.svelte';
  import Condition from '../../widgets/Condition.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Section from './Section.svelte';

  let { market, trigger, latest }: { market: RuntimeMarket; trigger: string; latest: readonly NoTradeLatest[] } = $props();

  let env = $state.raw<PortfolioRiskEnvelope | null>(null);
  let error = $state<FetchError | null>(null);
  let seq = 0;

  function load() {
    const mine = ++seq;
    void requestRuntime({ kind: 'portfolioRisk', market }).then((outcome) => {
      if (mine !== seq) return;
      if (outcome.kind === 'error') {
        error = outcome.error;
        return;
      }
      error = null;
      if (outcome.env.schema === 'ui.portfolio_risk.v1') env = outcome.env;
    });
  }

  $effect(() => {
    void trigger;
    load();
  });

  const d = $derived(env !== null && env.data.market === market ? env.data : null);
  const max = $derived(Math.max(1, ...(d?.sectors ?? []).map((s) => s.holdings)));
  /** 섹터 상한 조건으로 마지막 판정이 보류된 열린 후보(서버 빠진 조건의 앞 코드가 SECTOR_HOLD_CAP 인 행). */
  const capped = $derived(latest.filter((r) => r.open && r.missing_condition !== null && /^\s*SECTOR_HOLD_CAP\b/.test(r.missing_condition)));
  const pctText = (bp: number | null) => (bp === null ? '—' : `${(bp / 100).toFixed(1)}%`);
  const nameOf = (r: { name: string | null; symbol: string | null; instrument_id: string }) => r.name ?? r.symbol ?? r.instrument_id;
</script>

<Section dense id="{market}-sectors" title="섹터 · 보유" meta={d ? { tone: 'muted', text: `보유 ${d.summary.holdings}종목` } : null}>
  {#if error && !d}
    <ErrorState {error} onretry={load} compact />
  {:else if !d}
    <SkLines lines={4} />
  {:else}
    {#if d.sectors.length === 0}
      <p class="blank">{d.account_blank_reason ?? '보유 없음 — 섹터 노출 없음'}</p>
    {:else}
      <div class="sx head" aria-hidden="true"><span>섹터</span><span>보유</span><span class="r">평가 비중</span></div>
      {#each d.sectors as s (s.id)}
        <div class="sx">
          <span>{s.name}</span>
          <span class="cnt"><span class="meter" aria-hidden="true"><i style:width="{(s.holdings / max) * 100}%"></i></span><span class="tnum r">{s.holdings}</span></span>
          <span class="tnum r">{pctText(s.weight_bp)}</span>
        </div>
      {/each}
    {/if}
    {#if capped.length}
      <p class="cap">
        <span class="k">섹터 상한으로 보류</span>
        {#each capped as r, i (r.candidate_id)}{i ? ' · ' : ''}<span use:tip={r.missing_condition}>{nameOf(r)}</span>{/each}
      </p>
      <p class="cond"><Condition text={capped[0].missing_condition ?? ''} short /></p>
    {/if}
    <p class="blank">상한 · 주문 대기 · 빈 자리 · 섹터별 열린 후보 — 서버가 싣지 않음(러너는 섹터 상한을 미진입 조건으로만 냄)</p>
    <ContractGap
      field="섹터 · 보유 상한(상한 값 · 주문 대기 · 빈 자리 · 섹터별 열린 후보)"
      reason="러너 계획기가 상한을 미진입 조건 SECTOR_HOLD_CAP{'{'}sector,held{'}'} 로만 냄 — ui.runtime_auto.v1 · ui.portfolio_risk.v1 에 섹터별 상한 · 주문 대기 · 열린 후보 칸 없음"
      compact
    />
  {/if}
</Section>

<style>
  .sx {
    display: grid;
    grid-template-columns: minmax(90px, 1fr) minmax(120px, 1.4fr) 72px;
    gap: 14px;
    align-items: center;
    padding: 7px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  .sx.head {
    padding-top: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .cnt {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 28px;
    gap: 10px;
    align-items: center;
  }

  .meter {
    position: relative;
    height: 6px;
    border-radius: 3px;
    background: var(--s3);
  }

  .meter i {
    position: absolute;
    inset: 0 auto 0 0;
    border-radius: 3px;
    background: var(--ink2);
  }

  .r {
    text-align: right;
  }

  .blank,
  .cond {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .cap {
    margin-top: 10px;
    font-size: var(--fs-14);
    color: var(--warn);
  }

  .cap .k {
    margin-right: 8px;
    color: var(--ink3);
    font-size: var(--fs-12);
  }
</style>
