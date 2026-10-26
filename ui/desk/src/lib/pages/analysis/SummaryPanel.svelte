<script lang="ts">
  /**
   * 지표 판정(종목분석 머리) — 지표 요약과 지표 판정을 한 목록으로(2026-10-08 대표님 "지표 요약을 지표판정에 녹이고"):
   * 추세 · 가격 위치 · 밸류에이션 · 수익성·안정성 · 성장 · 수급(국장) · 일정 · 그 밖의 지표를 핵심 수치가 든 짧은 행으로.
   * 문장을 지어내지 않는다 — 행마다 생산자 값과 그 판정(`metric_evaluations.v1`)을 옮기고, 차트 값(이동평균 대비 · 252세션 위치)은
   * 서버 차트 겹침 값 그대로다. 핵심 레벨은 글로 적지 않고 차트 위 선으로만 그린다(같은 날 대표님 "글로 적어봤자 눈에 안 들어와").
   * 값이 없는 행은 흐린 짧은 사유(툴팁 전문).
   * `rows` = 그릴 행(2026-10-14 개편 — 행마다 그 내용의 절로). 2026-10-19 변경 1 뒤로 종목분석은 추세 · 가격 위치 · 수급 행만
   * (수급·주주 절) — 지표 판정 지표(밸류에이션 · 수익성 · 성장 · 그 밖)는 요약 절의 JudgeGrid 한 곳. 판정 규칙·모집단 출처는 `source` 가
   * 참인 곳 한 번만.
   * 폰(≤ 760px, 2026-10-26 — 한 줄에 다섯 값이 두 줄로 접히던 것): 추세 · 가격 위치 · 수급은 한 행씩(`PhoneRow` — 항목 | 머리 값 하나,
   * 회색 줄 = 나머지 값). 그 밖의 행은 데스크 줄 그대로(글자 13px 이상).
   */
  import type { ChartData, MetricEvaluation, OverviewBody } from '../../data/instrument';
  import { say } from '../../glossary';
  import { tip } from '../../shell/tooltip.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import SourceNote from './SourceNote.svelte';
  import Verdict from './Verdict.svelte';
  import { field, kstShort, metricValueText, numberText, priceText, signedPct } from './view';

  type SummaryRow = 'trend' | 'position' | 'valuation' | 'quality' | 'growth' | 'flow' | 'calendar' | 'others';

  let {
    market,
    body,
    chart,
    rows = ['trend', 'position', 'valuation', 'quality', 'growth', 'flow', 'calendar', 'others'],
    source = true,
  }: {
    market: 'KR' | 'US';
    body: OverviewBody | null;
    chart: ChartData | null;
    rows?: readonly SummaryRow[];
    /** 판정 규칙·모집단 출처 줄을 이 자리에 그릴지(여러 절이 나눠 그리면 한 곳만). */
    source?: boolean;
  } = $props();
  const want = (r: SummaryRow) => rows.includes(r);

  const ov = $derived(chart?.tf === 'D1' ? chart.overlays : null);
  const evals = $derived(body?.metric_evaluations ?? null);
  const metric = (key: string): MetricEvaluation | null => evals?.metrics.find((m) => m.metric === key) ?? null;
  const drawdown = $derived(field(body?.derived.value ?? null, 'drawdown'));
  const iv = $derived(body?.investor_latest ?? null);
  const earnings = $derived(body?.upcoming_earnings?.value ?? null);
  const gapOf = (f: string) => body?.gaps.find((g) => g.field === f)?.reason ?? null;

  const qty = (v: number | null) => (v === null ? '—' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${numberText(Math.abs(v))}`);
  const HOUR: Record<string, string> = { bmo: '장 시작 전', amc: '장 마감 뒤', dmh: '장중' };
  /** 위 행들이 이미 보이는 지표 — 나머지(시가총액 · 매출총이익률 · 유동비율 · 이자보상배율 · 변동성 · 새 지표)는 "그 밖의 지표" 행. */
  const SHOWN = new Set(['per', 'pbr', 'roa_pct', 'operating_margin_pct', 'debt_ratio_pct', 'piotroski_f_score', 'revenue_yoy_pct', 'drawdown_from_close_pct']);
  const others = $derived((evals?.metrics ?? []).filter((m) => !SHOWN.has(m.metric)).map((m) => [m.metric, null] as [string, string | null]));

  const phone = $derived(viewport.narrow);
  /** 폰 추세 줄 — 이동평균 대비(서버 차트 겹침 값 그대로). */
  const trendLine = $derived(
    ov && ov.ma.length
      ? ov.ma.map((m) => `${m.window}일 ${m.close_vs_pct === null ? '—' : signedPct(m.close_vs_pct)}`).join(' · ')
      : (chart?.overlays?.blank_reason ?? chart?.bars_blank_reason ?? '일봉 겹침 값 없음'),
  );
  /** 폰 가격 위치 — 큰 값 = 3년 고점 대비 하락, 회색 줄 = 252세션 범위 · 고점 · 섹터 판정. */
  const pos = $derived.by(() => {
    const r = ov?.range_52w ?? null;
    const range = r && r.position_pct !== null ? `252세션 ${priceText(r.low)} ~ ${priceText(r.high)} 중 ${Math.round(r.position_pct ?? 0)}%` : r?.blank_reason ? '252세션 범위 없음' : null;
    const dd = drawdown && field(drawdown, 'peak_close') !== null ? drawdown : null;
    const ddPct = dd ? field(dd, 'drawdown_from_close_pct') : null;
    const peak = dd ? `3년 고점 ${numberText(field(dd, 'peak_close'))}(${String(field(dd, 'peak_close_date') ?? '—').slice(2).replace(/-/g, '.')})` : null;
    const s = metric('drawdown_from_close_pct')?.sector ?? null;
    const verdict = s && s.status === 'READY' && s.verdict ? `섹터 ${say('metricVerdict', s.verdict)}` : null;
    return {
      line: [range, peak, verdict].filter(Boolean).join(' · ') || '가격 위치 값 없음',
      value: typeof ddPct === 'number' ? `−${ddPct.toFixed(1)}%` : null,
    };
  });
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

{#if phone}
  <div class="plist">
    {#if want('trend')}<PhoneRow title="추세" aside="이동평균 대비" line={trendLine} />{/if}
    {#if want('position')}<PhoneRow title="가격 위치" line={pos.line} value={pos.value} note={pos.value ? '3년 고점 대비' : null} />{/if}
    {#if market === 'KR' && want('flow')}
      <PhoneRow
        title="수급"
        aside={iv?.date ?? null}
        line={iv ? `기관 ${qty(iv.institution_net_qty)}주 · 개인 ${qty(iv.individual_net_qty)}주` : (gapOf('investor_today') ?? '종목 수급 값 없음')}
        value={iv ? `${qty(iv.foreign_net_qty)}주` : null}
        valueTone={iv && iv.foreign_net_qty ? (iv.foreign_net_qty > 0 ? 'up' : 'down') : null}
        note={iv ? '외국인' : null}
      />
    {/if}
  </div>
{/if}
<dl class="sum">
  {#if want('trend') && !phone}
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
  {/if}

  {#if want('position') && !phone}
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
  {/if}

  {#if want('valuation')}
  <div class="row">
    <dt>밸류에이션</dt>
    <dd>{@render metricRow([['per', null], ['pbr', null]])}</dd>
  </div>
  {/if}

  {#if want('quality')}
  <div class="row">
    <dt>수익성 · 안정성</dt>
    <dd>{@render metricRow([['roa_pct', null], ['operating_margin_pct', null], ['debt_ratio_pct', null], ['piotroski_f_score', '피오트로스키']])}</dd>
  </div>
  {/if}

  {#if want('growth')}
  <div class="row">
    <dt>성장</dt>
    <dd>{@render metricRow([['revenue_yoy_pct', '매출 증가율(전년 대비)']])}</dd>
  </div>
  {/if}

  {#if market === 'KR' && want('flow') && !phone}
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

  {#if want('calendar')}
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
  {/if}

  {#if others.length && want('others')}
    <div class="row">
      <dt>그 밖의 지표</dt>
      <dd>{@render metricRow(others)}</dd>
    </div>
  {/if}
</dl>
{#if evals && source}
  <p class="src">
    <SourceNote
      lines={[
        evals.rule_version ? `판정 규칙 ${evals.rule_version}` : null,
        evals.as_of ? `기준 ${kstShort(evals.as_of)}` : null,
        evals.universe_count !== null ? `비교 모집단 = 같은 시장 분석 종목 ${evals.universe_count}개` : null,
        '위치 = 비교군 안 값의 크기(백분위 67 이상 높음 · 33 이하 낮음) · 판정 = 지표별 방향 규칙(생산자)',
      ]}
    />
  </p>
{:else if source && gapOf('metric_evaluations')}
  <p class="src">지표 판정 블록 없음 — {gapOf('metric_evaluations')}</p>
{/if}

<style>
  .src {
    margin: 6px 0 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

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

  .plist {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    border-top: 1px solid var(--line);
  }

  @media (max-width: 760px) {
    .src {
      font-size: 13px;
    }

    dt {
      font-size: 15px;
      color: var(--ink2);
    }
  }
</style>
