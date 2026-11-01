<script lang="ts">
  /**
   * 종목 화면의 후보 칸(레일 '시나리오' 구획, DESK-1101-RUN P1-2) — 후보 장부(`ui.ai_selection.v1` `symbol=`)의 이 종목 행: 단계 줄 ·
   * 단계 · AI 최종 등급 · 이유 한 줄 · 진입가 · 현재가 · 진입까지 · 카드 · 종목 등급, 셋업이 여럿이면 셋업마다 한 줄(단계 · 진입 · 무효 ·
   * 손절). 자동매매 › 후보 · 브리핑 러너 후보와 같은 행 · 같은 칸(`candidateLedger.ts`)이라 숫자가 화면마다 다를 수 없다(정민님 P3 —
   * 삼성전자 셋업 표 '관찰' vs 종목분석 '러너 셋업 시나리오 없음').
   * 그 아래 계획 요약(`SummaryLines`, `ui.symbol_plan.v1`) — 장부에 이 종목 행이 있으면 계획의 '지금' · '기다리는 자리' 줄은 장부 행이
   * 대신한다(같은 사실을 두 원천이 다르게 말하지 않게). 계획 상세는 '봇 판단' 절 그대로. 단계는 서버 값 — 화면은 단계 줄에 놓을 뿐.
   */
  import { untrack } from 'svelte';
  import { LEDGER_PIPELINE, type AiSelectionData } from '../../../data/aiSelection';
  import { requestRuntime } from '../../../data/client.svelte';
  import type { RequestError } from '../../../data/http';
  import type { FetchError } from '../../../data/protocol';
  import type { SymbolPlanData } from '../../../data/symbolPlan';
  import { say } from '../../../glossary';
  import { now } from '../../../now.svelte';
  import { headClause } from '../../../blank';
  import { tip } from '../../../shell/tooltip.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { ledgerCells, rowOf, stageStep } from '../../auto/candidateLedger';
  import { priceText, setupText } from '../../auto/candidates';
  import SummaryLines from './SummaryLines.svelte';

  let {
    market,
    symbol,
    plan,
    planError = null,
    planPending = false,
    planSince = null,
    onplanretry,
  }: {
    /** 주소의 시장 · 종목(없으면 칸을 그리지 않는다). */
    market: 'KR' | 'US' | null;
    symbol: string | null;
    plan: SymbolPlanData | null;
    planError?: RequestError | null;
    planPending?: boolean;
    planSince?: number | null;
    onplanretry: () => void;
  } = $props();

  let data = $state.raw<AiSelectionData | null>(null);
  let error = $state<FetchError | null>(null);
  let seq = 0;

  function load() {
    const mine = ++seq;
    const m = market;
    const s = symbol;
    if (m === null || s === null) return;
    void requestRuntime({ kind: 'aiSelection', market: m, symbol: s }).then((outcome) => {
      if (mine !== seq) return;
      if (outcome.kind === 'error') {
        error = outcome.error;
        return;
      }
      error = null;
      if (outcome.env.schema === 'ui.ai_selection.v1' && outcome.env.data.market === m && outcome.env.data.symbol === s) data = outcome.env.data;
    });
  }

  // 종목이 바뀌면 새로(지난 종목의 행을 보이지 않게), 분마다 다시.
  const beat = $derived(Math.floor(now.ms / 60_000));
  let shown = '';
  $effect(() => {
    const key = `${market}:${symbol}`;
    void beat;
    if (key !== shown) {
      shown = key;
      data = null;
      error = null;
    }
    untrack(load);
  });

  const row = $derived(data && symbol ? rowOf(data.rows, symbol) : null);
  const cells = $derived(row ? ledgerCells(row) : null);
  const step = $derived(row ? stageStep(row.stage) : null);
  const priceOf = (v: string | null) => (v === null ? null : priceText(v));
</script>

<div class="lg" aria-label="후보 장부">
  {#if row && cells && step}
    <ol class="steps" aria-label="후보 단계" style:--done={Math.max(0, step.at)}>
      {#each LEDGER_PIPELINE as s, i (s)}
        <li class:done={i < step.at} class:now={i === step.at} class:stopped={i === step.at && step.stopped} aria-current={i === step.at ? 'step' : undefined}><i aria-hidden="true"></i>{say('ledgerStage', s)}</li>
      {/each}
    </ol>
    <p class="state">
      <b class:hot={cells.hot}>{cells.stage}</b>
      {#if cells.ai}<span class="ai">AI {cells.ai}</span>{/if}
    </p>
    <p class="why">{cells.reason}</p>
    <dl class="kv tnum">
      {#if cells.entry}<div><dt>진입가</dt><dd>{cells.entry}</dd></div>{/if}
      <div><dt>현재가</dt><dd use:tip={row.current?.blank_reason ?? null}>{cells.current ?? '—'}</dd></div>
      {#if cells.distance}<div><dt>진입까지</dt><dd>{cells.distance}</dd></div>{/if}
      {#if cells.card}<div><dt>셋업 카드</dt><dd>{cells.card}</dd></div>{/if}
      <div><dt>종목 등급</dt><dd use:tip={row.stock_grade_blank_reason}>{cells.stock ?? '—'}</dd></div>
    </dl>
    {#if row.setups.length > 1}
      <ul class="setups" aria-label="이 종목의 셋업">
        {#each row.setups as s (s.key)}
          <li class:lead={s.key === row.lead?.key}>
            <span class="sn">{setupText(s)}</span>
            <span class="ss">{say('ledgerStage', s.stage)}</span>
            <span class="sl tnum">{[s.entry ? `진입 ${priceOf(s.entry)}` : null, s.invalidation ? `무효 ${priceOf(s.invalidation)}` : null, s.stop ? `손절 ${priceOf(s.stop)}` : null].filter(Boolean).join(' · ')}</span>
          </li>
        {/each}
      </ul>
    {/if}
  {:else if data}
    <!-- 장부에 이 종목이 없으면 "후보 아님"(서버 문장은 툴팁), 그 밖의 빈칸은 서버 사유 머리말(2026-11-02 화면 점검). -->
    {@const why = data.absent ? { head: '후보 아님', tip: data.absent } : headClause(data.blank_reason ?? '후보 아님')}
    <p class="dim" use:tip={why.tip}>{why.head}</p>
  {:else if error}
    <p class="dim" use:tip={error.message}>후보 장부 — 받지 못함</p>
  {:else}
    <SkLines lines={2} label="후보 장부" />
  {/if}
</div>

<SummaryLines {plan} error={planError} pending={planPending} since={planSince} onretry={onplanretry} ledger={row !== null} />

<style>
  .lg {
    display: grid;
    gap: 6px;
    min-width: 0;
    padding: 12px 0 4px;
  }

  .steps {
    position: relative;
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
    margin: 0 0 4px;
    padding: 0;
    list-style: none;
  }

  .steps::before,
  .steps::after {
    content: '';
    position: absolute;
    top: 5px;
    left: calc(100% / 14);
    height: 2px;
    background: var(--s3);
  }

  .steps::before {
    right: calc(100% / 14);
  }

  .steps::after {
    width: calc(100% / 7 * var(--done));
    background: var(--pt);
  }

  .steps li {
    position: relative;
    z-index: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    font-size: var(--fs-12);
    color: var(--ink3);
    text-align: center;
  }

  .steps i {
    width: 12px;
    height: 12px;
    border-radius: 50%;
    background: var(--s3);
    box-shadow: 0 0 0 3px var(--bg);
  }

  .steps .done {
    color: var(--ink2);
  }

  .steps .done i {
    background: var(--pt);
  }

  .steps .now {
    color: var(--ink);
    font-weight: 600;
  }

  .steps .now i {
    background: var(--bg);
    box-shadow: 0 0 0 3px var(--bg), inset 0 0 0 3px var(--pt);
  }

  .steps .stopped i {
    box-shadow: 0 0 0 3px var(--bg), inset 0 0 0 3px var(--ink3);
  }

  .state {
    display: flex;
    align-items: baseline;
    gap: 10px;
    margin: 0;
  }

  .state b {
    font-size: var(--fs-16);
    font-weight: 600;
    color: var(--ink);
  }

  .state b.hot {
    color: var(--pt);
  }

  .ai {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .why {
    margin: 0;
    font-size: var(--fs-14);
    line-height: 1.5;
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .kv {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 16px;
    margin: 0;
    font-size: var(--fs-13);
  }

  .kv div {
    display: flex;
    gap: 6px;
  }

  .kv dt {
    color: var(--ink3);
  }

  .kv dd {
    margin: 0;
    color: var(--ink);
  }

  .setups {
    display: grid;
    margin: 4px 0 0;
    padding: 0;
    list-style: none;
  }

  .setups li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    column-gap: 10px;
    padding: 6px 0;
    border-top: 1px solid var(--line);
    font-size: var(--fs-13);
  }

  .setups li.lead .sn {
    font-weight: 600;
  }

  .ss {
    color: var(--ink2);
  }

  .sl {
    grid-column: 1 / -1;
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .dim {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink3);
  }
</style>
