<script lang="ts">
  import { parseMacroEconomicReading } from '../../data/macroEconomicReading';
  import { kstShort, numberText } from '../analysis/view';
  import LaborContext from './LaborContext.svelte';

  /** `observedOnly` = 관측값이 있을 때만 그린다 — 보류 사유 문장(`reason` · `blankReason`)을 화면에 올리지 않는 쪽(일정 팝업, 2026-10-26). */
  let { value, blankReason = null, observedOnly = false }: { value: unknown; blankReason?: string | null; observedOnly?: boolean } = $props();
  const reading = $derived(parseMacroEconomicReading(value));
</script>

{#if observedOnly ? !!reading?.observation : reading || blankReason}
  <section class="economic" aria-label="경제적 의미와 조건부 경로">
    <h3>경제적 의미 · 조건부 경로</h3>
    {#if reading?.observation}
      {@const observation = reading.observation}
      <p class="meaning">{observation.text}</p>
      <dl>
        <div><dt>{reading.metricLabel}</dt><dd>{observation.period} · {numberText(observation.value)}{observation.unit}</dd></div>
        {#if observation.previous !== null}<div><dt>같은 공식 시계열의 직전 달</dt><dd>{observation.previousPeriod} · {numberText(observation.previous)}{observation.unit}</dd></div>
        {:else}<div><dt>직전 달 비교</dt><dd>{observation.priorReason}</dd></div>{/if}
      </dl>
      {#if reading.labor}<LaborContext value={reading.labor} />{/if}
      {#if reading.laborBlankReason}<p>{reading.laborBlankReason}</p>{/if}
      {#each reading.hypotheses as hypothesis, i (i)}
        <details>
          <summary>{hypothesis.title}</summary>
          <p><strong>확인할 조건</strong> · {hypothesis.condition}</p>
          <p><strong>반대 경로</strong> · {hypothesis.opposite}</p>
          <p class="label">시장 관측</p><ul>{#each hypothesis.marketChecks as check, j (j)}<li>{check}</li>{/each}</ul>
          <p class="label">기업 연결 전 확인</p><ul>{#each hypothesis.companyChecks as check, j (j)}<li>{check}</li>{/each}</ul>
        </details>
      {/each}
      <details>
        <summary>기준시점 · 수집 근거 · 해석 범위</summary>
        <p>판단 기준 {reading.asOf ? kstShort(reading.asOf) : '미확인'} · 실제값 수집 {reading.capturedAt ? kstShort(reading.capturedAt) : '미확인'}</p>
        {#if reading.definitionUrl}<a href={reading.definitionUrl} target="_blank" rel="noopener noreferrer">공식 지표 정의 ↗</a>{/if}
        <ul>{#each reading.limits as limit, i (i)}<li>{limit}</li>{/each}</ul>
      </details>
    {:else}
      <p>{reading?.reason ?? blankReason}</p>
    {/if}
  </section>
{/if}

<style>
  .economic { font-size: 12px; line-height: 1.65; }
  h3 { font-size: 13px; margin: 0 0 10px; }
  .meaning { color: var(--ink1); }
  dl { margin: 12px 0; }
  dl div { display: flex; flex-wrap: wrap; gap: 6px 12px; margin: 6px 0; }
  dt { color: var(--ink3); }
  dd { margin: 0; }
  details { padding: 10px 0; border-bottom: 1px solid var(--line2); }
  summary { cursor: pointer; }
  p { margin: 8px 0; }
  ul { padding-left: 18px; margin: 6px 0; color: var(--ink2); }
  .label { color: var(--ink3); }
</style>
