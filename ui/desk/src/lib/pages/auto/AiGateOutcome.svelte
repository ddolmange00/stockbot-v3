<script lang="ts">
  /**
   * 자동매매 › 수익 'AI 관문 성과'(DESK-1101 §4-9 · §5-6, RUN P1-9 — 정민님 2026-11-01 "AI FINAL vs WATCH·REJECT(S/A) 3·5·10세션
   * 초과수익·손절률·MFE, AI 시나리오 vs 원래 시나리오 반사실"). 자기 완결 구획 — 시장 하나를 받아 제 원천(`ui.ai_measure.v1`, 요청 때 읽음)을
   * 스스로 읽는다. 수익 페이지 재구성 때 그대로 옮겨 붙인다.
   * 기간 [3 | 5 | 10세션] 하나 → 측정 × 최종 후보 · 관심 · 제외 표, 최종 후보 − 관심·제외 차, AI 조정 반사실(원래 → AI). 숫자 · 비율 ·
   * 표본 상태(표본 적음 = 30건 또는 5세션 미만)는 서버 값 그대로(`aiGateOutcome.ts`). 빈 칸은 '—' + 사유(툴팁).
   */
  import { requestRuntime } from '../../data/client.svelte';
  import type { AiMeasureData } from '../../data/aiGateOutcome';
  import type { FetchError } from '../../data/protocol';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import LoadingNote from '../../widgets/state/LoadingNote.svelte';
  import {
    contrastCell,
    counterfactualHead,
    counterfactualLines,
    demotedLine,
    exclusionsLine,
    groupLabel,
    headLine,
    horizonOf,
    horizonOptions,
    measureLines,
  } from './aiGateOutcome';

  let { market }: { market: 'KR' | 'US' } = $props();

  let data = $state.raw<AiMeasureData | null>(null);
  let error = $state<FetchError | null>(null);
  let loading = $state(false);
  let seq = 0;
  function load() {
    const m = market;
    const mine = ++seq;
    loading = true;
    void requestRuntime({ kind: 'aiMeasure', market: m }).then((outcome) => {
      if (mine !== seq) return;
      loading = false;
      if (outcome.kind === 'error') {
        error = outcome.error;
        return;
      }
      error = null;
      if (outcome.env.schema === 'ui.ai_measure.v1' && outcome.env.data.market === m) data = outcome.env.data;
    });
  }
  $effect(() => {
    void market;
    data = null;
    load();
  });

  let pick = $state('3');
  const options = $derived(data ? horizonOptions(data) : []);
  const h = $derived(data ? horizonOf(data, Number(pick)) : null);
  const lines = $derived(h ? measureLines(h) : []);
  const contrast = $derived(h ? contrastCell(h) : null);
  const cfHead = $derived(h ? counterfactualHead(h) : null);
  const cfLines = $derived(h ? counterfactualLines(h) : []);
  const head = $derived(data ? headLine(data, now.minute) : []);
  const left = $derived(data ? exclusionsLine(data) : null);
  const demoted = $derived(data ? demotedLine(data) : null);
</script>

<section class="aig" aria-label="AI 관문 성과">
  <header class="hd">
    <h3 class="tt">AI 관문 성과</h3>
    {#if options.length}
      <Segmented label="측정 기간" {options} value={pick} onchange={(id: string) => (pick = id)} />
    {/if}
  </header>

  {#if !data}
    {#if error}
      <ErrorState {error} pending={loading} onretry={load} />
    {:else}
      <LoadingNote label="AI 관문 성과" />
    {/if}
  {:else if data.status !== 'READY' || !h}
    <p class="why">{data.blank_reason ?? data.horizons_blank_reason ?? '측정 기간이 없음'}</p>
  {:else}
    <p class="note tnum">{head.join(' · ')}</p>
    <div class="tw">
      <table class="t tnum">
        <thead>
          <tr>
            <th scope="col">측정</th>
            {#each h.groups as g (g.group)}<th scope="col">{groupLabel(g.group)}</th>{/each}
          </tr>
        </thead>
        <tbody>
          {#each lines as line (line.key)}
            <tr>
              <th scope="row">{line.label}</th>
              {#each line.cells as c, i (i)}
                <td class:up={c.tone === 'up'} class:down={c.tone === 'down'} use:tip={c.why}>{c.text ?? '—'}</td>
              {/each}
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    {#if contrast}
      <p class="diff tnum">
        최종 후보 − 관심 · 제외 초과수익
        <span class:up={contrast.tone === 'up'} class:down={contrast.tone === 'down'} use:tip={contrast.why}>{contrast.text ?? '—'}</span>
      </p>
    {/if}

    <h4 class="st">AI 시나리오 조정 — 원래 → AI{#if cfHead}<span class="cnt tnum"> · {cfHead}</span>{/if}</h4>
    {#if h.counterfactual.n === 0}
      <p class="why">{h.counterfactual.before.why.fill_rate ?? '조정이 검증을 통과한 관측 없음'}</p>
    {:else}
      <table class="t cf tnum">
        <thead>
          <tr><th scope="col">측정</th><th scope="col">원래 시나리오</th><th scope="col">AI 조정</th></tr>
        </thead>
        <tbody>
          {#each cfLines as line (line.key)}
            <tr>
              <th scope="row">{line.label}</th>
              {#each line.cells as c, i (i)}
                <td class:up={c.tone === 'up'} class:down={c.tone === 'down'} use:tip={c.why}>{c.text ?? '—'}</td>
              {/each}
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
    {#if left}<p class="note">{left}</p>{/if}
    {#if demoted}<p class="note">{demoted}</p>{/if}
  {/if}
</section>

<style>
  .aig {
    display: grid;
    gap: var(--sp-12, 12px);
    min-width: 0;
    padding-top: var(--sp-16, 16px);
    border-top: 1px solid var(--line);
  }
  .hd {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--sp-16, 16px);
    flex-wrap: wrap;
  }
  .tt {
    margin: 0;
    font-size: var(--fs-15, 15px);
    font-weight: 600;
    color: var(--ink);
  }
  .st {
    margin: var(--sp-8, 8px) 0 0;
    font-size: var(--fs-14, 14px);
    font-weight: 600;
    color: var(--ink);
  }
  .cnt {
    font-weight: 400;
    color: var(--ink3);
  }
  .note,
  .why {
    margin: 0;
    font-size: var(--fs-13, 13px);
    color: var(--ink3);
  }
  .why {
    color: var(--ink2);
  }
  .diff {
    margin: 0;
    font-size: var(--fs-13, 13px);
    color: var(--ink2);
  }
  .diff span {
    margin-left: 6px;
    font-weight: 600;
    color: var(--ink);
  }
  .tw {
    overflow-x: auto;
  }
  .t {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-13, 13px);
  }
  .t.cf {
    max-width: 520px;
  }
  .t th,
  .t td {
    padding: 6px 8px;
    border-bottom: 1px solid var(--line);
    text-align: right;
    white-space: nowrap;
  }
  .t th[scope='row'] {
    text-align: left;
    font-weight: 400;
    color: var(--ink2);
  }
  .t thead th {
    font-weight: 600;
    color: var(--ink2);
  }
  .up {
    color: var(--up);
  }
  .down {
    color: var(--down);
  }
</style>
