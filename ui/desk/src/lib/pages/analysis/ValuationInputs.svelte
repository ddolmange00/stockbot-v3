<script lang="ts">
  import { parseValuationInputs, type ValuationInput } from '../../data/valuationInputs';
  import { sourceName } from '../../reasons.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SourceNote from './SourceNote.svelte';
  import { numberText } from './view';
  // 해시·판본 문자열은 본문에 두지 않는다(2026-10-14 개편 — 명세 문제 10): 원천 판본은 원천 줄 툴팁, 입력 지문은 출처 표지.
  let { valuation }: { valuation: unknown } = $props();
  const view = $derived.by(() => {
    try { return { value: parseValuationInputs(valuation), error: null }; }
    catch (e) { return { value: null, error: e instanceof Error ? e.message : '입력 근거 확인 실패' }; }
  });
  const names = ['per', 'pbr', 'bps', 'eps'] as const;
  const fields: Record<string, string> = { net_income: '순이익', total_equity: '자본총계', listed_shares: '주식수', book_equity: '자본', ttm_net_income: 'TTM 순이익', eps: '연간 EPS', earnings_yield: '연환산 이익수익률', book_to_price: '연환산 장부가 비율', market_cap: '시가총액', equity_controlling: '지배주주 자본', treasury_shares_common: '자기주식(보통주)' };
  const nodeName = (n: ValuationInput): string =>
    n.kind === 'DERIVED_MARKET_CAP' ? '완료 종가 × 주식수' : n.kind === 'STATEMENTS_TTM_EPS' ? '최근 4분기 지배주주 EPS' : fields[String(n.field)] ?? '원 입력';
  /** 주식 수 기준(생산자 `shares_basis`) → 화면 말. */
  const SHARES_BASIS: Readonly<Record<string, string>> = {
    SEC_DILUTED_WAVG: '희석 가중평균 주식 수 · 기간값, 시점 발행주식 수와 구분',
    SEC_COMMON_OUTSTANDING: '유통 보통주 수(자기주식 제외) · 시점값',
    COMMON_LISTED: '보통주 상장주식 수 · 시점값',
  };
  const rows = (input: ValuationInput[]): ValuationInput[] => input.flatMap((n) => n.kind === 'DERIVED_MARKET_CAP' ? [n, ...rows(n.inputs ?? [])] : [n]);
</script>

{#if view.error}<p class="muted" role="status">{view.error}</p>
{:else if view.value}
  <details class="inputs">
    <summary>지표별 입력·기간·판본</summary>
    <p class="muted">PER과 PBR의 재무 기간은 각각 확인합니다. 원천 시각은 당시 시스템 가용 시각의 증명이 아닙니다.</p>
    {#each names as name (name)}
      {@const metric = view.value.metrics[name]}
      <div class="metric">
        <strong>{name.toUpperCase()} · {metric.state === 'NOT_READY' ? '보류' : '산출값'}</strong>
        {#if metric.reason}<p>{metric.reason}</p>{/if}
        <ul>
          {#each rows(metric.inputs) as node, i (i)}
            <li>
              <span>{nodeName(node)} · {node.value === null ? '자료 없음' : numberText(node.value)}</span>
              {#if node.kind === 'STATEMENTS_TTM_EPS' && typeof node.label === 'string'}<span class="muted">{node.label}{typeof node.through === 'string' ? ` · ${node.through} 분기 말까지` : ''}</span>{/if}
              {#if (node.kind === 'STATEMENTS_EQUITY_CONTROLLING' || node.kind === 'STATEMENTS_TREASURY_SHARES') && typeof node.as_of === 'string'}<span class="muted" use:tip={typeof node.source === 'string' ? `계정 · 접수 ${node.source}` : null}>공시 전 계정 재무 · {node.as_of} 기준{node.kind === 'STATEMENTS_TREASURY_SHARES' ? ' · BPS 분모 = 상장주식 수 − 자기주식' : ''}</span>{/if}
              {#if typeof node.period === 'string'}<span class="muted">{node.period} · {node.statement_scope === 'CONSOLIDATED' ? '연결' : node.statement_scope === 'SEPARATE' ? '개별' : '범위 미확인'} · {String(node.currency)} ×{String(node.unit)}</span>{/if}
              {#if typeof node.row_as_of === 'string'}<span class="muted">자료 묶음 기준 {node.row_as_of}{typeof node.field_as_of === 'string' ? '' : ' · 계정별 기준일은 미보존'}</span>{/if}
              {#if typeof node.field_as_of === 'string'}<span class="muted">{node.field === 'listed_shares' ? '주식 수 보고 기준' : '자본 보고 기준'} {node.field_as_of}</span>{/if}
              {#if node.field === 'listed_shares'}<span class="muted">{SHARES_BASIS[String(node.shares_basis)] ?? '주식 종류·평균/시점 구분은 이 원천 판본에 미보존'}</span>{/if}
              {#if typeof node.source_id === 'string'}<span class="muted" use:tip={typeof node.source_revision === 'string' ? `원천 판본 ${node.source_revision}` : null}>{sourceName(node.source_id) ?? '이름 없는 원천'}</span>{/if}
            </li>
          {/each}
        </ul>
      </div>
    {/each}
    <p class="digest"><SourceNote lines={[`입력 지문 ${view.value.sha256}`]} /></p>
  </details>
{:else}<p class="muted">이 판본은 지표별 입력 근거를 제공하지 않습니다.</p>{/if}

<style>
  .inputs { margin-top: var(--sp-12); font-size: var(--fs-12); }
  summary { cursor: pointer; color: var(--ink2); }
  .metric { padding: var(--sp-8) 0; border-bottom: 1px solid var(--line); }
  ul { margin: var(--sp-8) 0; padding-left: var(--sp-16); }
  li { margin: var(--sp-8) 0; }
  li span { display: block; }
  .muted { color: var(--ink3); font-size: var(--fs-12); margin: var(--sp-8) 0; }
  .digest { padding-top: var(--sp-8); }
</style>
