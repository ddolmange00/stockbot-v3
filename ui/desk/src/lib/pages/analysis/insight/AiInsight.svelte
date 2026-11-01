<script lang="ts">
  /**
   * 종목 › 종목분석 › AI 인사이트(DESK-1101 §5-8 · P2-3, 정민님 11-01 고른 시안 A) — 결론 한 줄 + 단타 · 스윙 · 중장기 비교표 + 시나리오 경로 +
   * 반대 논거 · 일정 · 진입 전 확인 · 봇이 보는 것. 판단 · 문장 · 레벨 가격 · 손익비 · 아직 맞는지는 작성기 · 서버가 정한 그대로(`ui.ai_insight.v1`)
   * — 화면은 판단을 만들지 않는다. 문장 끝 [근거 n]을 누르면 인용한 사실(이름 · 값 · 출처 · 시점), 근거 id 는 화면에 없다.
   * - 요청은 사람이 누를 때만(외부 호출 비용): 저장본이 없으면 [AI 분석 요청], 있으면 [다시 분석](저장본이 아직 맞으면 새로 부르기).
   * - 작성 중: 단계(대기열 → 자료 묶기 → 작성 → 검사 → 완료)와 경과, 지난 저장본은 아래 그대로. 실패: 원인을 말로 + 다시.
   * - 폰(≤ 760px): 같은 덩어리를 세로로 — 비교표는 관점마다 한 줄.
   */
  import { desk } from '../../../data/client.svelte';
  import { activeRequest, budgetLine, reportBlocker } from '../../../data/companyReport';
  import { failedInsight } from '../../../data/aiInsight';
  import { NO_REASON } from '../../../blank';
  import { kstHm } from '../../../format';
  import { causeView } from '../../../glossary-report';
  import { now } from '../../../now.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
  import LoadingNote from '../../../widgets/state/LoadingNote.svelte';
  import AiSentences from '../../auto/AiSentences.svelte';
  import InsightPath from './InsightPath.svelte';
  import InsightSentence from './InsightSentence.svelte';
  import type { InsightTracker } from './insight.svelte';
  import {
    STEPS,
    agreementWord,
    confidenceWord,
    horizonWord,
    levelPrice,
    levelText,
    rewardRiskText,
    slotWord,
    stanceTone,
    stanceWord,
    stepIndex,
    stepLine,
    verdictSub,
    verdictWord,
  } from './insightView';

  let { tracker }: { tracker: InsightTracker } = $props();

  const d = $derived(tracker.data);
  const ins = $derived(d?.insight ?? null);
  const active = $derived(activeRequest(d));
  const failed = $derived(failedInsight(d));
  const blocker = $derived(d ? reportBlocker(d) : null);
  const blockerView = $derived(blocker ? causeView(blocker.reason) : null);
  const budget = $derived(d ? budgetLine(d.budget) : null);
  /**
   * [다시 분석] = 늘 새로 부르기(리드 11-01, 정민님 위임 — 다시 분석을 누른 사람은 새 판단을 원한다; 일 $10 · 월 $200 상한은 그대로).
   * 첫 [AI 분석 요청](저장본 없음)만 같은 기준의 저장본이 있으면 그것을 쓴다(서버 캐시).
   */
  const again = $derived(ins !== null);
  const canAsk = $derived(d !== null && blocker === null && active === null && !tracker.busy);
  const reused = $derived(d?.request?.state === 'DONE' && d.request.reused && ins !== null && d.request.completed_at !== null);

  const progress = $derived.by(() => {
    if (!active) return null;
    const at = active.stage_started_at ?? active.started_at ?? active.requested_at;
    const since = Date.parse(at);
    return {
      step: stepIndex(active.state),
      line: stepLine(active.state, active.queue_position, active.facts_count),
      since: Number.isFinite(since) ? since : null,
      note: d?.worker.silent && d.worker.blank_reason ? causeView(d.worker.blank_reason) : null,
    };
  });

  const failure = $derived.by(() => {
    if (tracker.postError) return { text: `분석 요청 거절 — ${tracker.postError.message}`, tip: null };
    if (!failed) return null;
    const why = failed.failure ? causeView(failed.failure) : { text: NO_REASON, tip: '서버가 실패 원인을 보내지 않음' };
    return { text: `분석 실패 — ${why.text}`, tip: [kstHm(failed.completed_at ?? failed.requested_at, now.minute), why.tip].filter(Boolean).join(' · ') };
  });

  const verdict = $derived(ins ? verdictWord(ins.verdict_now) : null);
  const scenarioTitle = $derived(ins?.scenario ? `시나리오 경로 — ${horizonWord(ins.scenario.horizon).text}` : '시나리오 경로');
</script>

<div class="ai">
  {#if !d}
    {#if desk.fixture}
      <p class="dim">예제 화면 — AI 인사이트를 묻지 않음</p>
    {:else if tracker.error}
      <p class="line">AI 인사이트 상태를 받지 못함 — {tracker.error.message} <button type="button" class="btn" onclick={() => tracker.refresh()} disabled={tracker.pending}>다시 시도</button></p>
    {:else}
      <LoadingNote verb="AI 인사이트 상태 묻는 중" since={tracker.since} />
    {/if}
  {:else}
    {#if progress}
      <div class="progress" role="status">
        <ol class="steps">
          {#each STEPS as s, i (s.key)}
            <li class:done={i < progress.step} class:now={i === progress.step}>{s.label}</li>
          {/each}
        </ol>
        <LoadingNote verb={progress.line} since={progress.since} always />
        {#if progress.note}<p class="line warn" use:tip={progress.note.tip}>{progress.note.text}</p>{/if}
      </div>
    {/if}

    {#if failure}<p class="line warn" use:tip={failure.tip}>{failure.text}</p>{/if}

    {#if blocker && blockerView && active === null}
      <p class="line" class:unknown={!blockerView.known} use:tip={blockerView.tip}>
        {blockerView.text}
        {#if blocker.action === 'recheck'}
          <button type="button" class="btn" onclick={() => tracker.refresh()} disabled={tracker.pending}>다시 확인</button>
        {:else if blocker.action === 'ask'}
          <button type="button" class="btn" onclick={() => tracker.ask(again)} disabled={tracker.busy}>다시 시도</button>
        {/if}
      </p>
    {/if}

    {#if ins}
      <div class="verdict" class:phone={viewport.narrow}>
        <div class="word {ins.verdict_now === 'BUY_NOW' ? 'buy' : ins.verdict_now === 'AVOID' ? 'avoid' : 'wait'}" class:unknown={!verdict?.known}>
          {verdict?.text}
          <small>{verdictSub(ins.verdict_now).text} · {confidenceWord(ins.confidence).text}</small>
        </div>
        <p class="headline">
          {#each ins.headline as s, i (i)}{#if i > 0}{' '}{/if}<InsightSentence sentence={s} />{/each}
        </p>
        <div class="meta">
          <span class="tnum" use:tip={`분석 비용 $${ins.cost_usd.toFixed(2)}${ins.facts_count !== null ? ` · 자료 ${ins.facts_count}개` : ''}${ins.missing_inputs ? ` · 읽지 못한 입력 ${ins.missing_inputs}개` : ''}`}>
            AI 분석 {kstHm(ins.created_at, now.minute)}{#if reused} · 저장본{/if}
          </span>
          {#if !progress && !blocker}
            <button type="button" class="btn" onclick={() => tracker.ask(again)} disabled={!canAsk} use:tip={budget?.text ?? null}>다시 분석</button>
          {/if}
        </div>
      </div>
      {#if ins.basis.current === false}
        <p class="line warn">{ins.basis.current_reason}</p>
      {:else if ins.basis.current === null && ins.basis.current_reason}
        <p class="dim" use:tip={ins.basis.current_reason}>지금도 봇 후보 기준과 맞는지 확인하지 못함</p>
      {/if}

      {#if viewport.narrow}
        <div class="rows">
          {#each ins.views as v (v.horizon)}
            <div class="prow">
              <b>{horizonWord(v.horizon).text}</b>
              <span class="why">
                {#each v.sentences as s, i (i)}{#if i > 0}{' '}{/if}<InsightSentence sentence={s} />{/each}
                {#if v.entry || v.stop || v.target}
                  <span class="lv tnum">진입 {levelPrice(v.entry)} · <span class="sl">손절 {levelPrice(v.stop)}</span> · <span class="tp">목표 {levelPrice(v.target)}</span>{#if v.reward_risk !== null} · {rewardRiskText(v.reward_risk)}{/if}</span>
                {/if}
              </span>
              <em class={stanceTone(v.stance)}>{stanceWord(v.stance).text}</em>
            </div>
          {/each}
        </div>
      {:else}
        <table class="h">
          <thead>
            <tr><th>관점</th><th>판단</th><th>핵심 근거</th><th class="r">진입</th><th class="r">손절</th><th class="r">목표</th><th class="r">손익비</th></tr>
          </thead>
          <tbody>
            {#each ins.views as v (v.horizon)}
              <tr>
                <td class="k">{horizonWord(v.horizon).text}</td>
                <td class="v {stanceTone(v.stance)}">{stanceWord(v.stance).text}</td>
                <td class="why">{#each v.sentences as s, i (i)}{#if i > 0}{' '}{/if}<InsightSentence sentence={s} />{/each}</td>
                <td class="n">{levelText(v.entry)}</td>
                <td class="n sl">{levelText(v.stop)}</td>
                <td class="n tp">{levelText(v.target)}</td>
                <td class="n">{rewardRiskText(v.reward_risk)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}

      <div class="two" class:phone={viewport.narrow}>
        <div class="sec">
          <span class="k">{scenarioTitle}</span>
          {#if ins.scenario}
            <InsightPath insight={ins} height={viewport.narrow ? 200 : 240} />
            <ul class="levels">
              {#each ins.scenario.levels as l (l.slot)}
                <li>
                  <span class="slot">{slotWord(l.slot).text}</span>
                  <span class="px tnum {l.slot === 'stop' || l.slot === 'invalidation' ? 'sl' : l.slot.startsWith('target') ? 'tp' : ''}">{levelText(l.level)}</span>
                  <span class="lw">{l.level.words}</span>
                  {#if l.reason}<span class="reason"><InsightSentence sentence={l.reason} /></span>{/if}
                </li>
              {/each}
            </ul>
            <p class="sum tnum">
              손익비 {rewardRiskText(ins.scenario.reward_risk)}{#if ins.scenario.risk_pct !== null} · 손절폭 {ins.scenario.risk_pct.toFixed(1)}%{/if}
              {#if ins.scenario.check}
                {#if ins.scenario.check.valid}
                  <span class="ok"> · 봇 시나리오 규칙 통과</span>
                {:else}
                  <span class="warn" use:tip={ins.scenario.check.failures.map((f) => f.text).join(' · ')}> · 봇 시나리오 규칙에 걸림 {ins.scenario.check.failures.length}건</span>
                {/if}
              {:else if ins.scenario.check_blank_reason}
                <span class="dim" use:tip={ins.scenario.check_blank_reason}> · 규칙 검사 없음</span>
              {/if}
            </p>
          {:else}
            <p class="dim">{ins.scenario_blank_reason ?? '시나리오 제안 없음'}</p>
          {/if}
        </div>
        <div class="side">
          <AiSentences title="반대 논거" sentences={ins.bear_case} tone="bear" />
          {#if ins.event_risk.length}
            <div class="event"><AiSentences title="일정" sentences={ins.event_risk} /></div>
          {/if}
          <AiSentences title="진입 전 확인" sentences={ins.watch_conditions} />
          <AiSentences title="봇이 보는 것" sentences={ins.bot_view} />
          <p class="agree">
            <span class="k">{agreementWord(ins.agreement).text}</span>
            {#if ins.agreement_note}<InsightSentence sentence={ins.agreement_note} />{/if}
          </p>
        </div>
      </div>
    {:else if !progress}
      <p class="dim">{d.insight_blank_reason ?? '이 종목의 AI 인사이트가 아직 없음'}</p>
      {#if !blocker}
        <p class="ask">
          <button type="button" class="btn primary" onclick={() => tracker.ask(false)} disabled={!canAsk}>AI 분석 요청</button>
          {#if budget}<span class="dim tnum" use:tip={budget.tip}>{budget.text}</span>{/if}
        </p>
      {/if}
    {/if}
  {/if}
</div>

<style>
  .ai {
    display: grid;
    gap: 16px;
    min-width: 0;
  }

  .dim {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .line {
    margin: 0;
    font-size: var(--fs-14);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .warn {
    color: var(--warn);
  }

  .ok {
    color: var(--ok);
  }

  .unknown {
    font-family: var(--f-mono);
  }

  .btn {
    font: inherit;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink);
    background: transparent;
    border: 1px solid var(--line2);
    border-radius: var(--r-ctl);
    padding: 6px 12px;
    cursor: pointer;
    transition: border-color var(--dur-hover) var(--ease);
  }

  .btn:hover:not(:disabled) {
    border-color: var(--ink3);
  }

  .btn:disabled {
    color: var(--ink3);
    cursor: default;
  }

  .btn:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  .btn.primary {
    color: var(--pt-ink);
    border-color: var(--pt);
  }

  .ask {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 16px;
    margin: 0;
  }

  /* 진행 단계 — 다섯 칸의 윗줄, 지금 칸만 강조색. */
  .progress {
    display: grid;
    gap: 8px;
  }

  .steps {
    display: flex;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-13);
  }

  .steps li {
    flex: 1;
    padding: 8px 0 0;
    color: var(--ink3);
    border-top: 2px solid var(--line2);
  }

  .steps li.done {
    color: var(--ink2);
    border-top-color: var(--ink2);
  }

  .steps li.now {
    color: var(--pt-ink);
    border-top-color: var(--pt);
    font-weight: 600;
  }

  /* 결론 띠 — 큰 판단 한 단어 | 이유 | 분석 시각 · 다시 분석. */
  .verdict {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    gap: 24px;
    align-items: center;
    padding: 0 0 16px;
    border-bottom: 1px solid var(--line);
  }

  .verdict.phone {
    grid-template-columns: minmax(0, 1fr);
    gap: 8px;
  }

  .word {
    font-size: 30px;
    font-weight: 700;
    letter-spacing: -0.01em;
    line-height: 1.2;
    color: var(--ink);
  }

  .verdict.phone .word {
    font-size: 24px;
  }

  .word small {
    display: block;
    margin-top: 4px;
    font-size: var(--fs-13);
    font-weight: 400;
    letter-spacing: 0;
    color: var(--ink3);
  }

  .word.buy {
    color: var(--up);
  }

  .word.avoid {
    color: var(--ink3);
  }

  .headline {
    margin: 0;
    font-size: var(--fs-16);
    line-height: 1.55;
    max-width: 75ch;
    color: var(--ink);
  }

  .verdict.phone .headline {
    font-size: var(--fs-15);
  }

  .meta {
    display: grid;
    justify-items: end;
    gap: 8px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .verdict.phone .meta {
    display: flex;
    justify-content: space-between;
    align-items: center;
  }

  /* 관점 비교표. */
  table.h {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-14);
  }

  table.h th {
    text-align: left;
    font-weight: 400;
    font-size: var(--fs-12);
    color: var(--ink3);
    padding: 6px 8px;
    border-bottom: 1px solid var(--line);
  }

  table.h th.r {
    text-align: right;
  }

  table.h td {
    padding: 12px 8px;
    border-bottom: 1px solid var(--line);
    vertical-align: top;
    color: var(--ink);
  }

  td.k {
    font-weight: 600;
    white-space: nowrap;
    width: 72px;
  }

  td.v {
    white-space: nowrap;
    width: 96px;
    font-weight: 600;
  }

  td.why {
    line-height: 1.6;
    color: var(--ink2);
  }

  td.n {
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
    text-align: right;
    white-space: nowrap;
  }

  .buy {
    color: var(--up);
  }

  .wait {
    color: var(--ink);
  }

  .avoid {
    color: var(--ink3);
  }

  .sl {
    color: var(--down);
  }

  .tp {
    color: var(--up);
  }

  /* 폰 — 관점마다 한 줄(이름 | 근거 · 레벨 | 판단). */
  .rows {
    display: grid;
  }

  .prow {
    display: grid;
    grid-template-columns: 56px minmax(0, 1fr) auto;
    gap: 8px;
    align-items: baseline;
    padding: 12px 0;
    border-bottom: 1px solid var(--line);
  }

  .prow b {
    font-weight: 600;
    font-size: var(--fs-15);
  }

  .prow .why {
    display: grid;
    gap: 4px;
    font-size: var(--fs-14);
    line-height: 1.5;
    color: var(--ink2);
  }

  .prow .lv {
    font-family: var(--f-mono);
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .prow em {
    font-style: normal;
    font-weight: 600;
    font-size: var(--fs-14);
    white-space: nowrap;
  }

  /* 시나리오 경로 | 위험 · 확인. */
  .two {
    display: grid;
    grid-template-columns: minmax(0, 1.25fr) minmax(0, 1fr);
    gap: 32px;
  }

  .two.phone {
    grid-template-columns: minmax(0, 1fr);
    gap: 24px;
  }

  .sec,
  .side {
    display: grid;
    gap: 16px;
    align-content: start;
    min-width: 0;
  }

  .sec {
    gap: 8px;
  }

  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .levels {
    display: grid;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-14);
  }

  .levels li {
    display: grid;
    grid-template-columns: 56px auto minmax(0, 1fr);
    gap: 4px 12px;
    align-items: baseline;
  }

  .slot {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .px {
    font-family: var(--f-mono);
    white-space: nowrap;
  }

  .lw {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .reason {
    grid-column: 2 / -1;
    color: var(--ink2);
    line-height: 1.55;
  }

  .sum {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .event :global(.sec p) {
    color: var(--warn);
  }

  .agree {
    display: grid;
    gap: 4px;
    margin: 0;
    font-size: var(--fs-15);
    line-height: 1.6;
    color: var(--ink);
  }

  @media (prefers-reduced-motion: reduce) {
    .btn {
      transition: none;
    }
  }
</style>
