<script lang="ts">
  /**
   * 지표 판정 표(요약 절 — 2026-10-19 정민님 변경 1: "밀도있게 … 가로로 길게 꾸역꾸역 화면 채우기 금지") — 생산자
   * `metric_evaluations.v1` 의 지표마다 한 칸: 이름 / 값 + 섹터 비교 판정 / 자기 이력 비교. 칸은 약 176px 격자로 채운다(한 줄로 늘이지 않음).
   * 판정 · 위치 · 백분위는 생산자 값 그대로(Verdict) — 화면은 새 판정을 만들지 않는다. 값이 없는 지표는 흐린 짧은 사유(툴팁 전문).
   * 차트 사실(이동평균 대비 · 252세션 위치 · 3년 고점 대비 하락)은 수급·주주 절의 추세 · 가격 위치 줄에 한 번만.
   */
  import type { OverviewBody } from '../../data/instrument';
  import { say } from '../../glossary';
  import { tip } from '../../shell/tooltip.svelte';
  import SourceNote from './SourceNote.svelte';
  import Verdict from './Verdict.svelte';
  import { kstShort, metricValueText } from './view';

  let { body }: { body: OverviewBody | null } = $props();

  /** 가격 위치 줄(수급·주주 절)이 이미 그리는 지표 — 같은 사실을 두 번 그리지 않는다. */
  const ELSEWHERE = new Set(['drawdown_from_close_pct']);
  const evals = $derived(body?.metric_evaluations ?? null);
  const metrics = $derived((evals?.metrics ?? []).filter((m) => !ELSEWHERE.has(m.metric)));
  const gap = $derived(body?.gaps.find((g) => g.field === 'metric_evaluations')?.reason ?? null);
  const label = (key: string): string => (key === 'piotroski_f_score' ? '피오트로스키' : key === 'revenue_yoy_pct' ? '매출 증가율(전년 대비)' : say('metric', key, key));
</script>

{#if metrics.length}
  <div class="grid" role="list" aria-label="지표 판정">
    {#each metrics as m (m.metric)}
      <div class="cell" role="listitem">
        <span class="k">{label(m.metric)}</span>
        {#if m.value !== null}
          <span class="v"><b class="tnum">{metricValueText(m.value, m.unit)}</b><Verdict c={m.sector} kind="sector" rule={evals?.rule_version ?? null} compact /></span>
          {#if m.self_history?.status === 'READY'}<span class="b"><Verdict c={m.self_history} kind="self" rule={evals?.rule_version ?? null} /></span>{/if}
        {:else}
          <span class="dim" use:tip={m.blank_reason ?? gap ?? '판정 블록에 값 없음'}>값 없음</span>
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
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(176px, 100%), 1fr));
    gap: 10px 20px;
    min-width: 0;
  }

  .cell {
    display: grid;
    align-content: start;
    gap: 1px;
    min-width: 0;
    padding-top: 6px;
    border-top: 1px solid var(--line);
  }

  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .v {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 8px;
  }

  b {
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
  }

  .b {
    font-size: var(--fs-12);
  }

  .dim {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .src {
    margin: 6px 0 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
