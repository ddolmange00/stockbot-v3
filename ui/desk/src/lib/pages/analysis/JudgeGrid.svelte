<script lang="ts">
  /**
   * 지표 판정 표(요약 탭 — 정민님 10-19 확정 시안): 맨 위 한 줄 = 섹터 판정 건수(유리 · 중립 · 불리 — 생산자 판정을 센 것뿐),
   * 표 = 지표 · 값 · 섹터 중앙 · 섹터 안 위치(점 · 백분위) · 판정 · 자기 n년 중앙 · n년 대비(위치 · 판정).
   * 값 · 중앙값 · 백분위 · 위치 · 판정은 생산자 `metric_evaluations.v1` 그대로 — 화면은 새 판정을 만들지 않는다. 비교 못 한 칸은 짧은 말 + 사유 툴팁.
   * 차트 사실(이동평균 대비 · 252세션 위치 · 3년 고점 대비 하락)은 수급·주주 탭의 추세 · 가격 위치 줄에 한 번만.
   */
  import type { MetricComparison, OverviewBody } from '../../data/instrument';
  import { say } from '../../glossary';
  import { tip } from '../../shell/tooltip.svelte';
  import SourceNote from './SourceNote.svelte';
  import { kstShort, metricValueText, numberText } from './view';

  let { body, pioHref = null }: { body: OverviewBody | null; /** 실적·밸류 탭의 피오트로스키 9항목(3×3) 주소. */ pioHref?: string | null } = $props();

  /** 가격 위치 줄(수급·주주 탭)이 이미 그리는 지표 — 같은 사실을 두 번 그리지 않는다. */
  const ELSEWHERE = new Set(['drawdown_from_close_pct']);
  const evals = $derived(body?.metric_evaluations ?? null);
  const metrics = $derived((evals?.metrics ?? []).filter((m) => !ELSEWHERE.has(m.metric)));
  const gap = $derived(body?.gaps.find((g) => g.field === 'metric_evaluations')?.reason ?? null);
  /** 피오트로스키 관측 점수(머리 응답 `piotroski` — 9항목 중 관측한 항목만 센 생산자 값). 비교 판정이 비어도 점수는 보인다. */
  const pio = $derived(body?.piotroski && body.piotroski.f_score !== null && body.piotroski.coverage !== null ? body.piotroski : null);
  const label = (key: string): string => (key === 'piotroski_f_score' ? '피오트로스키' : key === 'revenue_yoy_pct' ? '매출 증가율(전년 대비)' : say('metric', key, key));
  const ready = (c: MetricComparison | null): c is MetricComparison => c !== null && c.status === 'READY' && c.position !== null;
  /** 섹터 판정 건수 — 생산자 판정 코드를 센 것(새 판정 아님). */
  const tally = $derived.by(() => {
    const n = { FAVORABLE: 0, NEUTRAL: 0, UNFAVORABLE: 0 };
    for (const m of metrics) {
      const v = ready(m.sector) ? m.sector.verdict : null;
      if (v === 'FAVORABLE' || v === 'NEUTRAL' || v === 'UNFAVORABLE') n[v] += 1;
    }
    return n;
  });
  const years = $derived(metrics.find((m) => ready(m.self_history))?.self_history?.sample ?? null);
  const tone = (v: string | null) => (v === 'FAVORABLE' ? 'good' : v === 'UNFAVORABLE' ? 'bad' : 'mid');
  function sectorTip(c: MetricComparison): string {
    const span = c.peer_as_of_min && c.peer_as_of_max ? `동료 기준 ${kstShort(c.peer_as_of_min)} ~ ${kstShort(c.peer_as_of_max)}` : null;
    return [c.group ? `비교군 ${c.group} ${c.sample ?? '—'}종목` : null, c.rank_high !== null ? `큰 값 순 ${c.rank_high}위` : null, span].filter(Boolean).join(' · ');
  }
  function selfTip(c: MetricComparison): string {
    return c.periods.map((p, i) => `${p ?? '—'} ${c.values[i] === null || c.values[i] === undefined ? '—' : numberText(c.values[i])}`).join(' · ');
  }
</script>

{#if metrics.length}
  {#if tally.FAVORABLE + tally.NEUTRAL + tally.UNFAVORABLE > 0}
  <p class="tally">
    <span class="good">유리 {tally.FAVORABLE}</span> · <span class="mid">중립 {tally.NEUTRAL}</span> · <span class="bad">불리 {tally.UNFAVORABLE}</span>
    <span class="cap">섹터 비교</span>
  </p>
  {/if}
  <div class="tbl" role="table" aria-label="지표 판정">
    <div class="tr" role="row">
      <span class="th l" role="columnheader">지표</span>
      <span class="th" role="columnheader">값</span>
      <span class="th" role="columnheader">섹터 중앙</span>
      <span class="th l pos" role="columnheader">섹터 안 위치</span>
      <span class="th" role="columnheader">판정</span>
      <span class="th" role="columnheader">자기 {years ?? '—'}년</span>
      <span class="th" role="columnheader">{years ?? '—'}년 대비</span>
    </div>
    {#each metrics as m (m.metric)}
      {@const s = ready(m.sector) ? m.sector : null}
      {@const h = ready(m.self_history) ? m.self_history : null}
      <div class="tr" role="row">
        <span class="td l" role="cell">{#if m.metric === 'piotroski_f_score' && pioHref}<a class="go" href={pioHref}>{label(m.metric)}</a>{:else}{label(m.metric)}{/if}</span>
        {#if m.value === null && m.metric === 'piotroski_f_score' && pio}
          <span class="td span" role="cell" use:tip={m.blank_reason ?? gap ?? null}
            ><a class="go" href={pioHref ?? undefined}><b class="tnum">{pio.f_score}/{pio.coverage}</b> 충족 · 9항목 중 {pio.coverage} 관측</a></span
          >
        {:else if m.value !== null}
          <span class="td tnum v" role="cell">{metricValueText(m.value, m.unit)}</span>
          <span class="td tnum dim" role="cell">{s && s.median !== null ? metricValueText(s.median, m.unit) : ''}</span>
          <span class="td l pos" role="cell">
            {#if s && s.percentile !== null}
              <span class="dot" use:tip={sectorTip(s)}>
                <svg width="104" height="10" viewBox="0 0 104 10" role="img" aria-label="섹터 안 백분위 {s.percentile}">
                  <line x1="2" x2="102" y1="5" y2="5" />
                  <line class="mid" x1="52" x2="52" y1="1" y2="9" />
                  <circle class={tone(s.verdict)} cx={2 + s.percentile} cy="5" r="3" />
                </svg>
                <span class="tnum dim">백분위 {s.percentile}</span>
              </span>
            {:else}
              <span class="dim" use:tip={m.sector?.blank_reason ?? null}>섹터 비교 불가</span>
            {/if}
          </span>
          <span class="td verdict {tone(s?.verdict ?? null)}" role="cell">{s?.verdict ? say('metricVerdict', s.verdict) : ''}</span>
          <span class="td tnum dim" role="cell">{#if h && h.median !== null}<span use:tip={selfTip(h)}>{metricValueText(h.median, m.unit)}</span>{/if}</span>
          <span class="td" role="cell">
            {#if h}
              <span use:tip={selfTip(h)}>{say('metricPosition', h.position ?? '')}{#if h.verdict}<b class="vd {tone(h.verdict)}">{say('metricVerdict', h.verdict)}</b>{/if}</span>
            {:else if m.self_history?.blank_reason}
              <span class="dim" use:tip={m.self_history.blank_reason}>이력 비교 불가</span>
            {/if}
          </span>
        {:else}
          <span class="td dim span" role="cell" use:tip={m.blank_reason ?? gap ?? '판정 블록에 값 없음'}>{m.blank_reason ?? '값 없음'}</span>
        {/if}
      </div>
    {/each}
  </div>
{/if}
{#if evals}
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
{:else}
  <p class="src">지표 판정 블록 없음 — {gap ?? '머리 응답에 metric_evaluations 없음'}</p>
{/if}

<style>
  .tally {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 8px;
    font-size: var(--fs-15);
    font-weight: 700;
  }

  .cap {
    margin-left: 8px;
    font-size: var(--fs-12);
    font-weight: 400;
    color: var(--ink3);
  }

  /* 표(박스 없음, 1px 가로줄) — 내용 폭까지만. */
  .tbl {
    display: grid;
    width: max-content;
    max-width: 100%;
    overflow-x: auto;
    grid-template-columns: minmax(0, max-content) auto auto minmax(170px, max-content) auto auto auto;
    margin-top: 10px;
    font-size: var(--fs-13);
  }

  .tr {
    display: contents;
  }

  .th {
    padding: 6px 8px;
    border-bottom: 1px solid var(--line2);
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    text-align: right;
    white-space: nowrap;
  }

  .td {
    padding: 5px 8px;
    border-bottom: 1px solid var(--line);
    text-align: right;
    white-space: nowrap;
  }

  .th:first-child,
  .td:first-child {
    padding-left: 0;
  }

  .l {
    text-align: left;
  }

  .pos {
    padding-left: 16px;
  }

  .span {
    grid-column: 2 / -1;
    text-align: left;
    white-space: normal;
  }

  .v {
    font-family: var(--f-mono);
    font-weight: 600;
    color: var(--ink);
  }

  .tnum {
    font-family: var(--f-mono);
  }

  .dim {
    color: var(--ink2);
  }

  .dot {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .dot svg line {
    stroke: var(--line2);
    stroke-width: 1;
  }

  .dot .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  circle.good {
    fill: var(--up);
  }

  circle.bad {
    fill: var(--down);
  }

  circle.mid {
    fill: var(--ink3);
  }

  .verdict {
    font-weight: 600;
  }

  .good {
    color: var(--up);
  }

  .bad {
    color: var(--down);
  }

  .mid {
    color: var(--ink3);
  }

  .tally .mid {
    color: var(--ink2);
  }

  .vd {
    margin-left: 6px;
    font-weight: 600;
  }

  a.go {
    color: inherit;
    text-decoration: underline dotted;
    text-underline-offset: 3px;
  }

  a.go:hover {
    color: var(--ink);
  }

  a.go b {
    font-weight: 600;
    color: var(--ink);
  }

  .src {
    margin: 6px 0 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
