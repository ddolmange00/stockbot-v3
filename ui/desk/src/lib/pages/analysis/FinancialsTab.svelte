<script lang="ts">
  /**
   * 재무 탭(§5.4) — 기간 표(분석 정본 financial_periods 원값, 통화·단위는 행 값 그대로 — 환산 없음) + 매출·영업이익·순이익 막대 ·
   * 밸류에이션 · 피오트로스키 구성 · 사업 사실(원문). 막대 높이는 그 기간들의 최대값 대비 비율(배치)일 뿐 값이 아니다.
   */
  import type { FinancialsBody } from '../../data/instrument';
  import Blank from '../../widgets/state/Blank.svelte';
  import Section from '../auto/Section.svelte';
  import BlockView from './BlockView.svelte';
  import { ANALYSIS_KEY_LABELS, PERIOD_COLUMNS, field, numberText } from './view';

  let { body }: { body: FinancialsBody } = $props();

  const periods = $derived(Array.isArray(body.periods.value) ? (body.periods.value as unknown[]) : []);
  const BARS = ['revenue', 'operating_profit', 'net_income'] as const;
  const BAR_LABEL: Record<(typeof BARS)[number], string> = { revenue: '매출', operating_profit: '영업이익', net_income: '순이익' };
  const scale = $derived(Math.max(1, ...periods.flatMap((p) => BARS.map((k) => Math.abs(Number(field(p, k)) || 0)))));
  const bizFacts = $derived(Array.isArray(body.business_facts.value) ? (body.business_facts.value as unknown[]) : []);
</script>

<div class="stack">
  <Section id="fin-periods" eyebrow="F1" title="기간 재무" meta={body.periods.health ? { tone: body.periods.health === 'LIVE' ? 'ok' : 'warn', text: `근거 재무제표 · ${body.periods.health}` } : null}>
    {#if periods.length}
      <div class="bars" role="img" aria-label="기간별 매출·영업이익·순이익 막대(원값 비율)">
        {#each [...periods].reverse() as p, i (i)}
          <div class="period">
            {#each BARS as k (k)}
              {@const v = Number(field(p, k))}
              <span class="bar {k}" class:neg={v < 0} style:height="{Number.isFinite(v) ? (Math.abs(v) / scale) * 100 : 0}%" title="{BAR_LABEL[k]} {numberText(field(p, k))}"></span>
            {/each}
            <span class="pl mono">{String(field(p, 'period') ?? '—')}</span>
          </div>
        {/each}
      </div>
      <p class="legend"><span class="sw revenue"></span>매출 <span class="sw operating_profit"></span>영업이익 <span class="sw net_income"></span>순이익 · 통화 {String(field(periods[0], 'currency') ?? '—')} · 단위 {String(field(periods[0], 'unit') ?? '—')}</p>
      <div class="scroll">
        <table>
          <thead>
            <tr>
              <th scope="col">기간</th>
              {#each PERIOD_COLUMNS as k (k)}<th scope="col">{ANALYSIS_KEY_LABELS[k] ?? k}</th>{/each}
            </tr>
          </thead>
          <tbody>
            {#each periods as p, i (i)}
              <tr>
                <th scope="row" class="mono">{String(field(p, 'period') ?? '—')}</th>
                {#each PERIOD_COLUMNS as k (k)}<td class="tnum">{numberText(field(p, k))}</td>{/each}
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {:else}
      <Blank reason={body.periods.blank_reason} />
    {/if}
  </Section>

  <BlockView block={body.valuation} title="밸류에이션" />
  <BlockView block={body.piotroski} title="피오트로스키 구성" />

  <Section id="fin-biz" eyebrow="F2" title="사업 사실(원문)">
    {#each bizFacts as f, i (i)}
      <div class="fact">
        <p class="txt">{String(field(f, 'text') ?? '')}</p>
        <p class="src mono">{String(field(f, 'form_type') ?? field(f, 'receipt_no') ?? '')} {String(field(f, 'source_revision') ?? '')}</p>
      </div>
    {:else}
      <Blank reason={body.business_facts.blank_reason} />
    {/each}
    {#if body.business_facts.note}<p class="legend">생산자 메모 — {body.business_facts.note}</p>{/if}
  </Section>
</div>

<style>
  .stack {
    display: grid;
    gap: var(--sp-24);
  }

  .bars {
    display: flex;
    align-items: flex-end;
    gap: 12px;
    height: 160px;
    padding-bottom: 20px;
    position: relative;
  }

  .period {
    position: relative;
    display: flex;
    align-items: flex-end;
    gap: 2px;
    height: 100%;
    flex: 1 1 0;
    min-width: 24px;
  }

  .bar {
    flex: 1 1 0;
    min-height: 1px;
    background: var(--ink3);
  }

  .bar.revenue,
  .sw.revenue {
    background: var(--ink2);
  }

  .bar.operating_profit,
  .sw.operating_profit {
    background: var(--accent);
  }

  .bar.net_income,
  .sw.net_income {
    background: var(--ok);
  }

  .bar.neg {
    opacity: 0.45;
  }

  .pl {
    position: absolute;
    bottom: -18px;
    left: 0;
    font-size: 11px;
    color: var(--ink3);
    white-space: nowrap;
  }

  .sw {
    display: inline-block;
    width: 8px;
    height: 8px;
    margin: 0 4px 0 8px;
  }

  .legend {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .scroll {
    overflow-x: auto;
    margin-top: 8px;
  }

  table {
    border-collapse: collapse;
    font-size: var(--fs-13);
    min-width: 100%;
  }

  th,
  td {
    padding: 6px 8px;
    border-bottom: 1px solid var(--line);
    text-align: right;
    white-space: nowrap;
  }

  thead th {
    color: var(--ink3);
    font-weight: 500;
  }

  th[scope='row'] {
    text-align: left;
    color: var(--ink2);
  }

  .fact {
    padding: 10px 0;
    border-top: 1px solid var(--line);
  }

  .txt {
    font-size: var(--fs-14);
    color: var(--ink2);
    white-space: pre-line;
    overflow-wrap: anywhere;
  }

  .src {
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
