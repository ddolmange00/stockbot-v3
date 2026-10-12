<script lang="ts">
  /**
   * 핵심 수치(오른쪽 칸) — 생산자 `metric_evaluations.v1` 의 지표 전부를 값 + 짧은 판정 표식으로(섹터 동료 대비 · 자기 연간 이력
   * 대비). 좋고 나쁨은 생산자가 지표별 방향 규칙으로 낸 판정 코드뿐이다(화면은 판정을 만들지 않는다). 표본 수·백분위·중앙값은
   * 표식 툴팁. 값이 없는 지표는 한 줄로 모으고 사유는 툴팁. 판정 블록 자체가 없으면 서버 공백 사유 한 줄.
   */
  import { NO_REASON } from '../../blank';
  import type { MetricEvaluation, MetricEvaluations } from '../../data/instrument';
  import { say } from '../../glossary';
  import { tip } from '../../shell/tooltip.svelte';
  import SourceNote from './SourceNote.svelte';
  import Verdict from './Verdict.svelte';
  import { kstShort, metricValueText } from './view';

  let { evals, gap }: { evals: MetricEvaluations | null; gap: string | null } = $props();

  const ORDER = [
    'market_cap',
    'per',
    'pbr',
    'roa_pct',
    'operating_margin_pct',
    'gross_margin_pct',
    'revenue_yoy_pct',
    'debt_ratio_pct',
    'current_ratio_pct',
    'interest_coverage',
    'piotroski_f_score',
    'drawdown_from_close_pct',
    'realized_vol_annual_pct',
  ];

  const byKey = $derived(new Map((evals?.metrics ?? []).map((m) => [m.metric, m])));
  const present = $derived(
    [...ORDER, ...(evals?.metrics ?? []).map((m) => m.metric).filter((k) => !ORDER.includes(k))]
      .map((k) => byKey.get(k))
      .filter((m): m is MetricEvaluation => !!m && m.value !== null),
  );
  const missing = $derived((evals?.metrics ?? []).filter((m) => m.value === null));
</script>

<div class="metrics">
  {#if evals}
    <dl>
      {#each present as m (m.metric)}
        <div class="row">
          <dt>{say('metric', m.metric, m.metric)}{#if m.period}<span class="per">{m.period}</span>{/if}</dt>
          <dd class="val tnum">{metricValueText(m.value, m.unit)}</dd>
          <dd class="cmp">
            <Verdict c={m.sector} kind="sector" rule={evals.rule_version} compact />
            {#if m.self_history?.status === 'READY'}<Verdict c={m.self_history} kind="self" rule={evals.rule_version} compact />{/if}
          </dd>
        </div>
      {/each}
    </dl>
    {#if missing.length}
      <p class="none">
        값 없음 —
        {#each missing as m, i (m.metric)}{i ? ' · ' : ''}<span class="nm" use:tip={m.blank_reason}>{say('metric', m.metric, m.metric)}</span>{/each}
      </p>
    {/if}
    <p class="foot">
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
    <p class="none">{gap ?? `지표 판정 없음 — ${NO_REASON}`}</p>
  {/if}
</div>

<style>
  .metrics {
    display: grid;
    gap: 6px;
    min-width: 0;
  }

  dl {
    display: grid;
  }

  .row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    column-gap: 12px;
    row-gap: 1px;
    padding: 5px 0;
    border-bottom: 1px solid var(--line);
    align-items: baseline;
  }

  dt {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .per {
    margin-left: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .val {
    font-size: var(--fs-14);
    color: var(--ink);
    text-align: right;
  }

  .cmp {
    grid-column: 1 / -1;
    display: flex;
    flex-wrap: wrap;
    gap: 2px 12px;
  }

  .none,
  .foot {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .nm {
    text-decoration: underline dotted;
    text-underline-offset: 3px;
  }
</style>
