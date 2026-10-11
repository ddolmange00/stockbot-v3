<script lang="ts">
  import type { Block } from '../../data/instrument';
  import { parseFinancialComparison, type FinancialMetric } from '../../data/financialComparison';
  import Blank from '../../widgets/state/Blank.svelte';
  import Section from '../auto/Section.svelte';
  import SourceNote from './SourceNote.svelte';
  import { basisLabel, financialMethod, financialReason } from './financialView';
  import { kstShort, moneyText, numberText } from './view';

  let { block }: { block: Block } = $props();
  const comparison = $derived(parseFinancialComparison(block.value));
  const rows = [ { key: 'revenue', label: '매출' }, { key: 'operating_profit', label: '영업이익' },
    { key: 'net_income', label: '순이익' }, { key: 'operating_cash_flow', label: '영업현금흐름' },
    { key: 'free_cash_flow', label: '잉여현금흐름' }, { key: 'interest_paid', label: '이자지급액' } ] as const;
  const ratios = [ { key: 'cash_conversion', label: '현금전환', suffix: '배' },
    { key: 'free_cash_flow_margin_pct', label: 'FCF 마진', suffix: '%' }, { key: 'operating_margin_pct', label: '영업이익률', suffix: '%' } ] as const;
  const statusText = (metric: FinancialMetric) => metric.status === 'NOT_READY' ? financialReason(metric.reason) : metric.status === 'PROXY_INPUT' ? '대리 입력 포함' : '금액 계산 충족';
  const inputValue = (input: Record<string, unknown>, field: string): number | null => {
    const values = input.values;
    const value = values && typeof values === 'object' ? (values as Record<string, unknown>)[field] : null;
    return typeof value === 'number' && Number.isFinite(value) ? value : null;
  };
  const cumulativeInputs = (input: Record<string, unknown>): Record<string, unknown>[] => {
    const receipt = input.cash_flow_derivation;
    if (!receipt || typeof receipt !== 'object') return [];
    const inputs = (receipt as Record<string, unknown>).inputs;
    return Array.isArray(inputs) ? inputs.filter((row): row is Record<string, unknown> => !!row && typeof row === 'object' && !Array.isArray(row)) : [];
  };
  const originalAmount = (input: Record<string, unknown>, field: string): string => numberText(typeof input[field] === 'number' && Number.isFinite(input[field]) ? input[field] as number : null);
  const metadataRows = (value: unknown): [string, Record<string, unknown>][] => value && typeof value === 'object' && !Array.isArray(value) ? Object.entries(value).filter((entry): entry is [string, Record<string, unknown>] => !!entry[1] && typeof entry[1] === 'object' && !Array.isArray(entry[1])) : [];
  const flowName = (name: string): string => ({ revenue: '매출', operating_profit: '영업이익', net_income: '순이익', gross_profit: '매출총이익', operating_cash_flow: '영업현금흐름', capital_expenditure: '설비투자', eps: 'EPS', interest_paid: '현금 이자지급', free_cash_flow: 'FCF', interest_coverage: '영업이익 / 현금 이자지급 · 대리 계산', gross_margin_pct: '매출총이익률', revenue_yoy_pct: '매출 증가율', operating_profit_yoy_pct: '영업이익 증가율', net_income_yoy_pct: '순이익 증가율' } as Record<string, string>)[name] ?? name;
</script>

<Section id="fin-comparison" title="최근 네 회계분기 · TTM" observe={comparison?.authority ?? null}>
  {#if comparison && comparison.groups.length}
    <p class="dim">각 분기는 3개월, TTM은 동일 범위의 네 연속 분기입니다. 회계연도는 원자료 기준이며 달력연도와 다를 수 있습니다.</p>
    {#each comparison.groups as group (`${group.statement_scope}-${group.currency}`)}
      <div class="group">
        <p class="basis">{group.statement_scope === 'CONSOLIDATED' ? '연결' : group.statement_scope === 'SEPARATE' ? '별도' : '범위 미확인'} · {group.currency} · 금액 단위 1</p>
        <div class="scroll">
          <table>
            <thead><tr><th scope="col">계정</th>{#each group.quarters as q (`${q.fiscal_year}-${q.fiscal_quarter}`)}<th scope="col">FY{q.fiscal_year} Q{q.fiscal_quarter}</th>{/each}<th scope="col">TTM</th></tr></thead>
            <tbody>
              {#each rows as row (row.key)}
                <tr><th scope="row">{row.label}</th>
                  {#each [...group.quarters.map((q) => q.metrics[row.key]), group.ttm[row.key]] as metric, i (i)}
                    <td title={`${statusText(metric)} · ${financialMethod(metric.method)}`}>
                      <span class="tnum">{moneyText(metric.value, group.currency)}</span>
                      {#if metric.status !== 'READY'}<small>{metric.status === 'PROXY_INPUT' ? '대리 포함' : financialReason(metric.reason)}</small>{/if}
                    </td>
                  {/each}
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
        <dl class="ratios">
          {#each ratios as row (row.key)}
            {@const metric = group.ratios[row.key]}
            <div><dt>{row.label} · 동일 TTM</dt><dd class="tnum">{metric.value === null ? '—' : `${metric.value.toFixed(2)}${row.suffix}`}</dd>
              {#if metric.status !== 'READY'}<small>{statusText(metric)}</small>{/if}
            </div>
          {/each}
        </dl>
      </div>
    {/each}
    <SourceNote lines={[`계산 기준 ${kstShort(comparison.pit_cutoff)}`, block.health ? `원천 상태 ${block.health}` : '원천 상태 미확인', block.as_of ? `원천 기준 ${kstShort(block.as_of)}` : null, block.note]} />
    <p class="dim">통화 간 환산과 EPS·잔액 합산은 없습니다. 원공시 발표 시각은 이 계산에서 재구성하지 않으며, 계산 충족은 투자 적합성이나 진입 자격을 뜻하지 않습니다.</p>
    <details class="proof">
      <summary>계산에 사용한 원 재무 묶음 · {comparison.input_receipts.length}개 기간</summary>
      {#each comparison.input_receipts as input, i (i)}
        <div class="input">
          <strong>{String(input.period ?? '기간 미확인')}</strong>
          <p>{String(input.currency ?? '통화 미확인')} · 단위 {typeof input.unit === 'number' ? numberText(input.unit) : '미확인'} · 손익 {basisLabel(input.income_basis)} / 현금 {basisLabel(input.cash_flow_basis)}</p>
          <p>영업현금 {numberText(inputValue(input, 'operating_cash_flow'))} · FCF {numberText(inputValue(input, 'free_cash_flow'))}</p>
          <small class="revision" title={String(input.source_revision ?? '')}>원판본 {String(input.source_revision ?? '미확인')}</small>
          {#if input.flow_receipt_source}
            <details class="cumulative">
              <summary>SEC 계정별 실제 기간 · 파생 계산 근거</summary>
              {#each metadataRows(input.flow_periods) as [name, flow] (name)}
                <div class="original"><strong>{flowName(name)} · {basisLabel(flow.basis)}</strong>
                  <p>{String(flow.start ?? '시작 미확인')} ~ {String(flow.end ?? '종료 미확인')} · 원 계정 값 {originalAmount(flow, 'value')}</p>
                  {#if flow.reason}<small>{financialReason(String(flow.reason))}</small>{/if}
                </div>
              {/each}
              {#each metadataRows(input.flow_derivations) as [name, calculation] (name)}
                <p>{flowName(name)}: {originalAmount(calculation, 'value')}{calculation.reason ? ` · ${financialReason(String(calculation.reason))}` : ''}</p>
              {/each}
              <small class="revision">원 SEC 입력 지문 {String((input.flow_receipt_source as Record<string, unknown>).sha256)}</small>
              <small class="revision">원 입력 위치 {String((input.flow_receipt_source as Record<string, unknown>).path)}</small>
              <p>원 공시 접수일은 당시 시스템 수신 시각의 증거가 아닙니다. 현금 이자지급액 대리 계산을 발생주의 이자비용 배율로 해석하지 않습니다.</p>
            </details>
          {/if}
          {#if input.cash_flow_derivation}
            <details class="cumulative">
              <summary>3개월 환산에 사용한 원 누적 입력</summary>
              {#each cumulativeInputs(input) as original, j (j)}
                <div class="original">
                  <strong>{j === 0 ? '당기 누적' : '직전 누적'} · {String(original.period ?? '기간 미확인')}</strong>
                  <p>{String(original.currency ?? '통화 미확인')} · 단위 {typeof original.unit === 'number' ? numberText(original.unit) : '미확인'} · {basisLabel(original.cash_flow_basis)}</p>
                  <p>영업현금 {originalAmount(original, 'operating_cash_flow')} · FCF {originalAmount(original, 'free_cash_flow')} · 이자지급 {originalAmount(original, 'interest_paid')}</p>
                  <small class="revision">원판본 {String(original.source_revision ?? '미확인')}</small>
                  <small class="revision">원입력 내용 지문 {String(original.original_period_sha256 ?? '미확인')}</small>
                </div>
              {:else}<small>원 누적 입력 상세가 없습니다.</small>{/each}
            </details>
          {/if}
        </div>
      {/each}
    </details>
  {:else}
    <Blank reason={block.blank_reason ?? '비교 가능한 재무 자료가 없습니다'} compact />
  {/if}
</Section>

<style>
  .dim { color: var(--ink3); font-size: 12px; line-height: 1.7; }
  .group { margin: var(--sp-16) 0; }
  .basis { color: var(--ink2); font-size: 12px; }
  .scroll { overflow-x: auto; }
  table { width: 100%; border-collapse: collapse; font-size: 12px; }
  th, td { text-align: right; padding: 9px 10px; border-bottom: 1px solid var(--line2); vertical-align: top; }
  th:first-child { text-align: left; white-space: nowrap; }
  td small { display: block; color: var(--ink3); font-size: 12px; max-width: 140px; margin-left: auto; }
  .ratios { display: flex; flex-wrap: wrap; gap: var(--sp-24); margin: var(--sp-16) 0; }
  .ratios dt, .ratios small { color: var(--ink3); font-size: 12px; }
  .ratios dd { margin: 5px 0; }
  .proof { margin-top: var(--sp-16); font-size: 12px; }
  .input { padding: 12px 0; border-bottom: 1px solid var(--line2); }
  .input p { margin: 5px 0; color: var(--ink2); }
  .input small { display: block; color: var(--ink3); }
  .revision { overflow-wrap: anywhere; }
  .cumulative { margin-top: 8px; }
  .original { margin: 10px 0 10px 12px; }
</style>
