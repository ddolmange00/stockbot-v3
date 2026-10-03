<script lang="ts">
  import type { MacroLaborContext } from '../../data/macroLaborContext';
  import { numberText } from '../analysis/view';

  let { value }: { value: MacroLaborContext } = $props();
</script>

<section class="labor" aria-label="같은 수집 판본의 고용 구성">
  <h4>함께 읽는 고용 구성 · {value.period}</h4>
  <dl>
    {#each value.components as component (component.metric)}
      <div>
        <dt><a href={component.definitionUrl} target="_blank" rel="noopener noreferrer">{component.label} ↗</a> <small>{component.survey === 'CPS' ? '가구조사' : '사업체조사'}</small></dt>
        <dd>
          {#if component.observation}
            {@const obs = component.observation}
            <span>{numberText(obs.value)}{obs.unit}</span>
            {#if obs.change !== null}<span class="change">직전 월 대비 {numberText(obs.change)}{obs.changeUnit}</span>
            {:else}<span class="reason">{obs.changeReason}</span>{/if}
            {#if obs.previous !== null}<small>{obs.previousPeriod} · {numberText(obs.previous)}{obs.unit}</small>{/if}
          {:else}<span class="reason">{component.reason}</span>{/if}
        </dd>
      </div>
    {/each}
  </dl>
  {#each value.notes as note, i (i)}<p class="note">{note}</p>{/each}
  <details><summary>조사·단위·구성 해석의 범위</summary><ul>{#each value.limits as limit, i (i)}<li>{limit}</li>{/each}</ul></details>
</section>

<style>
  .labor { margin: 14px 0; }
  h4 { font-size: 12px; margin: 0 0 8px; }
  dl { margin: 0; }
  dl > div { padding: 8px 0; border-bottom: 1px solid var(--line2); }
  dt, dd { display: flex; flex-wrap: wrap; align-items: baseline; gap: 4px 10px; }
  dd { margin: 4px 0 0; }
  a { color: var(--ink2); }
  small, .change, .reason { color: var(--ink3); }
  .note { color: var(--ink2); }
  details { padding-top: 8px; }
  summary { cursor: pointer; }
  ul { padding-left: 18px; color: var(--ink3); }
</style>
