<script lang="ts">
  /**
   * 자동매매 › 포트폴리오 · 섹터 · 보유(TERDIEN v2 시안 V2AutoSetups, 2026-10-21 — DESK-1101 §5-10 으로 후보에서 옮김) — 섹터별 보유 종목 수 · 평가 비중은 `ui.portfolio_risk.v1`
   * `sectors[]`(러너 장부 — 시장 기본(모의) 계좌, 요청 때 읽음) 그대로. 상한 값 · 주문 대기 · 열린 후보의 섹터는 서버가 싣지 않는다 — 러너 계획기는
   * 상한을 미진입 조건 `SECTOR_HOLD_CAP{sector,held}` 로만 내보냈고, 러너 기록 세대 29부터 미진입 기록을 저장하지 않아 보류된 후보 이름도
   * 옮길 원천이 없다. 그래서 칸(빈 자리 · n/5 · 보류 이름)을 그리지 않는다. 화면이 상한을 세거나 판정하지 않는다.
   */
  import { requestRuntime } from '../../data/client.svelte';
  import type { PortfolioRiskEnvelope } from '../../data/portfolioRisk';
  import type { FetchError } from '../../data/protocol';
  import type { RuntimeMarket } from '../../data/runtime';
  import PhoneAlloc from '../../widgets/PhoneAlloc.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import Section from './Section.svelte';

  let { market, trigger }: { market: RuntimeMarket; trigger: string } = $props();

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
  const pctText = (bp: number | null) => (bp === null ? '—' : `${(bp / 100).toFixed(1)}%`);
</script>

<Section dense id="{market}-sectors" title="섹터 · 보유" meta={d ? { tone: 'muted', text: `보유 ${d.summary.holdings}종목` } : null}>
  {#if error && !d}
    <ErrorState {error} onretry={load} compact />
  {:else if !d}
    <SkLines lines={4} />
  {:else}
    {#if d.sectors.length === 0}
      <p class="blank">{d.account_blank_reason ?? '보유 없음 — 섹터 노출 없음'}</p>
    {:else if viewport.narrow}
      <!-- 폰(10-27 폰 시안 ← Portfolio Allocation): 평가 비중을 칸 나눈 막대 하나 + 범례 줄(섹터 · 보유 종목 수 · 비중). 비중은 서버 값 그대로. -->
      <PhoneAlloc
        label="섹터별 평가 비중"
        items={d.sectors.map((s) => ({ key: s.id, label: s.name, pct: s.weight_bp === null ? 0 : s.weight_bp / 100, aside: `${s.holdings}종목`, value: pctText(s.weight_bp) }))}
      />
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

  .blank {
    font-size: var(--fs-13);
    color: var(--ink3);
  }
</style>
