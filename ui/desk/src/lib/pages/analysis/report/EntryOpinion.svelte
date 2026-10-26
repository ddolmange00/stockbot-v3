<script lang="ts">
  /**
   * AI 진입 조언 한 덩이(FIX-1025 E15) — "지금 들어갈지 · 왜 · 조심할 점". 작성기가 이 화면의 셋업·시나리오·수치를 읽고 쓴 문장을 그대로
   * 옮긴다(화면은 판단을 만들지 않는다). 'AI 의견 · 자동매매 입력 아님'을 한 번 말한다.
   * - 조언 있음: 판단 · 결론 한 줄, 그 아래 까닭·조심할 점(각 1–3줄), 작성 시각·모델(툴팁 = 사실 기준 시각·비용).
   * - 대기·진행 중: 단계와 대기 순번(경과 시간). 실패·거절: 서버 문장 그대로 + [다시].
   * - 막는 까닭(작성기 꺼짐 · 엔진 키 · 이번 달 한도)이 있으면 단추 대신 그 원인. 없으면 [AI 진입 조언 받기] + 이번 달 남은 예산.
   */
  import { NO_REASON } from '../../../blank';
  import { desk } from '../../../data/client.svelte';
  import { activeRequest, budgetLine, failedOpinion, reportBlocker, VERDICT_WORD, OPINION_VERDICTS } from '../../../data/companyReport';
  import { kstHm } from '../../../format';
  import { causeView, reportSay } from '../../../glossary-report';
  import { tip } from '../../../shell/tooltip.svelte';
  import LoadingNote from '../../../widgets/state/LoadingNote.svelte';
  import type { OpinionTracker } from './opinion.svelte';

  let { tracker }: { tracker: OpinionTracker } = $props();

  const d = $derived(tracker.data);
  const op = $derived(d?.opinion ?? null);
  const active = $derived(activeRequest(d));
  const failed = $derived(failedOpinion(d));
  const blocker = $derived(d ? reportBlocker(d) : null);
  const blockerView = $derived(blocker ? causeView(blocker.reason) : null);
  const canAsk = $derived(d !== null && blocker === null && active === null && !tracker.busy);
  const budget = $derived(d ? budgetLine(d.budget) : null);

  const verdict = $derived.by(() => {
    if (!op) return null;
    const known = (OPINION_VERDICTS as readonly string[]).includes(op.verdict);
    return known ? VERDICT_WORD[op.verdict as (typeof OPINION_VERDICTS)[number]] : '판단 — 화면이 아직 모르는 값';
  });

  const written = $derived.by(() => {
    if (!op) return null;
    return { text: `작성 ${kstHm(op.created_at, 0)} · ${reportSay('model', op.model).text}`, tip: [op.facts_as_of ? `사실 기준 ${kstHm(op.facts_as_of, 0)}` : '사실 기준 시각을 작성기가 남기지 않음', `비용 $${op.cost_usd.toFixed(2)}`].join(' · ') };
  });

  const progress = $derived.by(() => {
    if (!active || !d) return null;
    const verb =
      active.state === 'QUEUED'
        ? active.queue_position !== null
          ? `조언 대기 ${active.queue_position}번째`
          : '조언 대기 중 — 서버가 순번을 보내지 않음'
        : `조언 ${reportSay('state', active.state).text}`;
    const at = active.stage_started_at ?? active.started_at ?? active.requested_at;
    const since = Date.parse(at);
    return { verb, since: Number.isFinite(since) ? since : null, note: d.worker.silent && d.worker.blank_reason ? causeView(d.worker.blank_reason) : null };
  });

  const failure = $derived.by(() => {
    if (tracker.postError) return { text: `조언 요청 거절 — ${tracker.postError.message}`, tip: null };
    if (!failed) return null;
    const why = failed.failure ? causeView(failed.failure) : { text: NO_REASON, tip: '서버가 실패 원인을 보내지 않음' };
    return { text: `조언 작성 실패 — ${why.text}`, tip: `${kstHm(failed.completed_at ?? failed.requested_at, 0)} · ${why.tip}` };
  });
</script>

<div class="eo">
  <div class="head" role="status">
    <h3 class="sub">AI 진입 조언</h3>
    <span class="dim">{d?.advice_only ?? 'AI 의견 — 자동매매 입력 아님'}</span>

    {#if !d}
      {#if desk.fixture}
        <span class="dim">예제 화면 — 조언을 묻지 않음</span>
      {:else if tracker.error}
        <span class="line">조언 상태를 받지 못함 — {tracker.error.message}</span>
        <button type="button" class="act" onclick={() => tracker.refresh()} disabled={tracker.pending}>다시 시도</button>
      {:else}
        <LoadingNote verb="조언 상태 묻는 중" since={tracker.since} />
      {/if}
    {:else}
      {#if written}<span class="dim tnum" use:tip={written.tip}>{written.text}</span>{/if}

      {#if progress}
        <LoadingNote verb={progress.verb} since={progress.since} always />
        {#if progress.note}<span class="line" use:tip={progress.note.tip}>{progress.note.text}</span>{/if}
      {/if}

      {#if failure}<span class="line" use:tip={failure.tip}>{failure.text}</span>{/if}

      {#if blocker && blockerView && active === null}
        <span class="line" class:unknown={!blockerView.known} use:tip={blockerView.tip}>{blockerView.text}</span>
        {#if blocker.action === 'recheck'}
          <button type="button" class="act" onclick={() => tracker.refresh()} disabled={tracker.pending}>다시 확인</button>
        {:else if blocker.action === 'ask'}
          <button type="button" class="act" onclick={() => tracker.ask()} disabled={tracker.busy} use:tip={'키를 넣었으면 — 작성기가 요청을 받을 때 키를 다시 확인함'}>다시 시도</button>
        {/if}
      {:else if !progress}
        <button
          type="button"
          class="act primary"
          onclick={() => tracker.ask()}
          disabled={!canAsk}
          use:tip={'셋업·시나리오·수치를 읽고 지금 들어갈지 · 왜 · 조심할 점을 씀 — 같은 사실이면 지난 조언을 다시 씀(비용 없음)'}
        >{op || failure ? '다시 받기' : 'AI 진입 조언 받기'}</button>
        {#if budget}<span class="dim tnum" use:tip={budget.tip}>{budget.text}</span>{/if}
      {/if}

      {#if !op && !progress && !failure && !blocker && d.opinion_blank_reason}
        <span class="dim">{d.opinion_blank_reason}</span>
      {/if}
    {/if}
  </div>

  {#if op}
    <p class="verdict"><strong>{verdict}</strong> — {op.headline}</p>
    <div class="cols">
      <div>
        <h4>까닭</h4>
        <ul>{#each op.reasons as r, i (i)}<li>{r}</li>{/each}</ul>
      </div>
      <div>
        <h4>조심할 점</h4>
        <ul>{#each op.cautions as c, i (i)}<li>{c}</li>{/each}</ul>
      </div>
    </div>
  {/if}
</div>

<style>
  .eo {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .sub {
    margin: 0;
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
  }

  .line {
    overflow-wrap: anywhere;
    color: var(--ink);
  }

  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .unknown {
    font-family: var(--f-mono);
    font-size: 0.92em;
  }

  .verdict {
    margin: 0;
    font-size: var(--fs-15);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .cols {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
    gap: 8px 24px;
  }

  h4 {
    margin: 0 0 4px;
    font-size: var(--fs-12);
    font-weight: 600;
    color: var(--ink3);
  }

  ul {
    margin: 0;
    padding-left: 16px;
    font-size: var(--fs-14);
    color: var(--ink2);
    line-height: 1.55;
  }

  .act {
    padding: 0 6px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .act:hover:not(:disabled) {
    border-color: var(--ink3);
  }

  .act:disabled {
    color: var(--ink3);
  }

  .primary {
    font-weight: 600;
  }
  /* 폰(≤ 760px): 사전에 없는 코드 글자도 13px 아래로 줄이지 않는다. */
  @media (max-width: 760px) {
    .unknown {
      font-size: max(13px, 0.92em);
    }
  }
</style>
