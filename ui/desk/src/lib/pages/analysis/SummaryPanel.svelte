<script lang="ts">
  /**
   * 종목 요약(종합 탭 맨 위) — 결론 먼저: 추세 · 가격 위치 · 밸류에이션 · 수익성·안정성 · 성장 · 수급(국장) · 핵심 레벨 · 일정을
   * 핵심 수치가 든 짧은 행으로. 문장을 지어내지 않는다 — 행마다 생산자 값과 그 판정(`metric_evaluations.v1`)을 옮기고,
   * 차트 값(이동평균 대비 · 52주 위치 · 스윙 지지/저항)은 서버 차트 겹침 값 그대로다. 값이 없는 행은 흐린 짧은 사유(툴팁 전문).
   */
  import type { ChartData, MetricEvaluation, OverviewBody } from '../../data/instrument';
  import { say } from '../../glossary';
  import { tip } from '../../shell/tooltip.svelte';
  import Verdict from './Verdict.svelte';
  import { field, kstShort, metricValueText, numberText, priceText, signedPct } from './view';

  let { market, body, chart }: { market: 'KR' | 'US'; body: OverviewBody | null; chart: ChartData | null } = $props();

  const ov = $derived(chart?.tf === 'D1' ? chart.overlays : null);
  const evals = $derived(body?.metric_evaluations ?? null);
  const metric = (key: string): MetricEvaluation | null => evals?.metrics.find((m) => m.metric === key) ?? null;
  const tech = $derived(body?.technicals.value ?? null);
  const drawdown = $derived(field(body?.derived.value ?? null, 'drawdown'));
  const iv = $derived(body?.investor_latest ?? null);
  const earnings = $derived(body?.upcoming_earnings?.value ?? null);
  const gapOf = (f: string) => body?.gaps.find((g) => g.field === f)?.reason ?? null;

  const qty = (v: number | null) => (v === null ? '—' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${numberText(Math.abs(v))}`);
  const HOUR: Record<string, string> = { bmo: '장 시작 전', amc: '장 마감 뒤', dmh: '장중' };
</script>

{#snippet metricCell(key: string, label: string | null = null)}
  {@const m = metric(key)}
  {#if m && m.value !== null}
    <span class="fact">
      <span class="k">{label ?? say('metric', key, key)}</span>
      <b class="tnum">{metricValueText(m.value, m.unit)}</b>
      <Verdict c={m.sector} kind="sector" rule={evals?.rule_version ?? null} />
      {#if m.self_history?.status === 'READY'}<Verdict c={m.self_history} kind="self" rule={evals?.rule_version ?? null} />{/if}
    </span>
  {/if}
{/snippet}

{#snippet metricRow(keys: [string, string | null][])}
  {@const found = keys.filter(([k]) => metric(k)?.value !== null && metric(k) !== null)}
  {#if found.length}
    {#each found as [k, l] (k)}{@render metricCell(k, l)}{/each}
  {:else}
    <span class="dim" use:tip={keys.map(([k, l]) => `${l ?? say('metric', k, k)} — ${metric(k)?.blank_reason ?? gapOf('metric_evaluations') ?? '판정 블록 없음'}`).join(' · ')}>값 없음</span>
  {/if}
{/snippet}

<dl class="sum">
  <div class="row">
    <dt>추세</dt>
    <dd>
      {#if ov && ov.ma.length}
        {#each ov.ma as m (m.window)}
          <span class="fact" use:tip={m.last !== null ? `${m.window}일 이동평균 ${numberText(m.last)}` : null}>
            <span class="k">{m.window}일선 대비</span>
            <b class="tnum" class:up={(m.close_vs_pct ?? 0) > 0} class:down={(m.close_vs_pct ?? 0) < 0}>{m.close_vs_pct === null ? '—' : signedPct(m.close_vs_pct)}</b>
          </span>
        {/each}
      {:else}
        <span class="dim" use:tip={chart?.overlays?.blank_reason ?? chart?.bars_blank_reason ?? null}>일봉 겹침 값 없음</span>
      {/if}
    </dd>
  </div>

  <div class="row">
    <dt>가격 위치</dt>
    <dd>
      {#if ov?.range_52w && ov.range_52w.position_pct !== null}
        {@const r = ov.range_52w}
        <span class="fact" use:tip={`252세션 고 ${priceText(r.high)}(${r.high_date ?? '—'}) · 저 ${priceText(r.low)}(${r.low_date ?? '—'}) · ${r.sessions ?? '—'}세션`}>
          <span class="k">252세션 범위</span>
          <b class="tnum">{priceText(r.low)} ~ {priceText(r.high)}</b>
          <span class="k">중 {Math.round(r.position_pct ?? 0)}% 지점</span>
        </span>
      {:else if ov?.range_52w?.blank_reason}
        <span class="dim" use:tip={ov.range_52w.blank_reason}>252세션 범위 없음</span>
      {/if}
      {#if drawdown && field(drawdown, 'peak_close') !== null}
        <span class="fact" use:tip={`${field(drawdown, 'window_start_date') ?? '—'} ~ ${field(drawdown, 'window_end_date') ?? '—'} 일봉 창 안 최고 종가 기준(사상 최고 아님)`}>
          <span class="k">3년 고점 {numberText(field(drawdown, 'peak_close'))}({String(field(drawdown, 'peak_close_date') ?? '—').slice(2).replace(/-/g, '.')}) 대비</span>
          <b class="tnum">하락 {typeof field(drawdown, 'drawdown_from_close_pct') === 'number' ? (field(drawdown, 'drawdown_from_close_pct') as number).toFixed(1) : '—'}%</b>
          <Verdict c={metric('drawdown_from_close_pct')?.sector ?? null} kind="sector" rule={evals?.rule_version ?? null} />
        </span>
      {/if}
    </dd>
  </div>

  <div class="row">
    <dt>밸류에이션</dt>
    <dd>{@render metricRow([['per', null], ['pbr', null]])}</dd>
  </div>

  <div class="row">
    <dt>수익성 · 안정성</dt>
    <dd>{@render metricRow([['roa_pct', null], ['operating_margin_pct', null], ['debt_ratio_pct', null], ['piotroski_f_score', '피오트로스키']])}</dd>
  </div>

  <div class="row">
    <dt>성장</dt>
    <dd>{@render metricRow([['revenue_yoy_pct', '매출 증가율(전년 대비)']])}</dd>
  </div>

  {#if market === 'KR'}
    <div class="row">
      <dt>수급</dt>
      <dd>
        {#if iv}
          <span class="fact" use:tip={`${iv.date ?? '—'} 정산 · 원천 ${iv.source ?? '—'}${iv.analysis_basis === 'DEEP_ANALYSIS' ? ' · 이 분석의 수급 자료' : ''}${iv.as_of ? ` · 자료 기준 ${kstShort(iv.as_of)}` : ''}${iv.decomposed === false ? ' · 기관 합계 있음 · 세부 분해 없음' : ''}`}>
            <span class="k">{iv.date ?? '—'}</span>
            <span class="k">외국인</span><b class="tnum" class:up={(iv.foreign_net_qty ?? 0) > 0} class:down={(iv.foreign_net_qty ?? 0) < 0}>{qty(iv.foreign_net_qty)}주</b>
            <span class="k">기관</span><b class="tnum" class:up={(iv.institution_net_qty ?? 0) > 0} class:down={(iv.institution_net_qty ?? 0) < 0}>{qty(iv.institution_net_qty)}주</b>
            <span class="k">개인</span><b class="tnum">{qty(iv.individual_net_qty)}주</b>
          </span>
        {:else}
          <span class="dim" use:tip={gapOf('investor_today')}>종목 수급 값 없음</span>
        {/if}
      </dd>
    </div>
  {/if}

  <div class="row">
    <dt>핵심 레벨</dt>
    <dd>
      {#if ov?.swings}
        {@const sw = ov.swings}
        <span class="fact" use:tip={sw.support_blank_reason}><span class="k">지지(스윙 저점)</span><b class="tnum">{priceText(sw.support)}</b></span>
        <span class="fact" use:tip={sw.resistance_blank_reason}><span class="k">저항(스윙 고점)</span><b class="tnum">{priceText(sw.resistance)}</b></span>
      {/if}
      {#if field(tech, 'vp_poc') !== null}
        <span class="fact" use:tip={`거래량 가치 영역 ${numberText(field(tech, 'vp_val'))} ~ ${numberText(field(tech, 'vp_vah'))} · 종목분석 기술지표`}><span class="k">거래 집중 가격</span><b class="tnum">{numberText(field(tech, 'vp_poc'))}</b></span>
      {/if}
      {#if field(tech, 'supply_zone_lo') !== null}
        <span class="fact" use:tip={`매물대 강도 ${numberText(field(tech, 'supply_zone_strength'))} · 종목분석 기술지표`}><span class="k">위 매물대</span><b class="tnum">{numberText(field(tech, 'supply_zone_lo'))} ~ {numberText(field(tech, 'supply_zone_hi'))}</b></span>
      {/if}
      {#if !ov?.swings && field(tech, 'vp_poc') === null}<span class="dim">레벨 값 없음</span>{/if}
    </dd>
  </div>

  <div class="row">
    <dt>일정</dt>
    <dd>
      {#if earnings && field(earnings, 'event_date') !== null}
        <span class="fact">
          <span class="k">실적 발표</span>
          <b class="tnum">{field(earnings, 'event_date')}</b>
          {#if typeof field(earnings, 'hour') === 'string'}<span class="k">{HOUR[field(earnings, 'hour') as string] ?? field(earnings, 'hour')}</span>{/if}
          {#if field(earnings, 'eps_estimate') !== null}<span class="k">EPS 예상 {numberText(field(earnings, 'eps_estimate'))}</span>{/if}
        </span>
      {:else}
        <span class="dim" use:tip={body?.upcoming_earnings?.blank_reason ?? null}>예정된 실적 발표 정보 없음</span>
      {/if}
    </dd>
  </div>
</dl>

<style>
  .sum {
    display: grid;
    min-width: 0;
  }

  .row {
    display: grid;
    grid-template-columns: 104px minmax(0, 1fr);
    column-gap: 12px;
    padding: 7px 0;
    border-bottom: 1px solid var(--line);
    align-items: baseline;
  }

  dt {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  dd {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 18px;
    min-width: 0;
    font-size: var(--fs-14);
    color: var(--ink);
  }

  .fact {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 6px;
  }

  .k {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  b {
    font-weight: 600;
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  .dim {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  @media (max-width: 640px) {
    .row {
      grid-template-columns: 1fr;
      row-gap: 2px;
    }
  }
</style>
