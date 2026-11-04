<script lang="ts">
  /**
   * [AI 판단] 탭(시안 A+ `aiPane`) — 후보로 골랐을 때 AI 가 한 말을 항목마다 한 줄로 접어 둔다: 판정 · 신뢰(+ 봇과 비교) · 근거(강점 ·
   * 재료 · 봇이 고른 이유는 한 줄 [더 보기] 뒤) · 반대 근거 · 위험(일정 D-n) · 조정(E/X/H/목표 지금 → AI, 검사 결과, 적용 또는 기록만) ·
   * 지켜볼 조건 · PM 메모 · 이력(세션마다 판정 + 한 줄). 줄을 누르면 그 문장이 인용한 사실이 펼쳐진다. 검수가 없으면 서버 말 그대로.
   */
  import type { AiSelectionDetail, AiSentence } from '../../../data/aiSelection';
  import { kstHm } from '../../../format';
  import { say } from '../../../glossary';
  import { now } from '../../../now.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { checkLine, eventHead, setupText } from '../../auto/candidates';
  import { adjustCells, type AiPick } from './detailModel';
  import SentenceLine from './SentenceLine.svelte';
  import type { Part } from './stockFacts.svelte';

  let { pick, detail, onretry }: { pick: AiPick; detail: Part<AiSelectionDetail>; onretry?: () => void } = $props();

  const d = $derived(pick.kind === 'review' ? detail.value : null);
  const rv = $derived(d?.review ?? null);
  const more = $derived(
    rv
      ? ([
          ['강점', rv.sections.strengths],
          ['재료', rv.sections.catalysts],
          ['봇이 고른 이유', rv.sections.bot_view],
        ] as [string, AiSentence[]][]).filter(([, l]) => l.length)
      : [],
  );
  let moreOpen = $state(false);
  let wrongOpen = $state(false);
  const adj = $derived(d ? adjustCells(d) : []);
  const sc = $derived(d?.scenario ?? null);
  const checkText = $derived.by(() => {
    if (!sc || sc.after === null) return null;
    if (sc.valid === false) return `검사 못 넘음: ${sc.failures.map((f) => f.text).join(' · ') || '서버가 깨진 검사를 적지 않음'}`;
    const c = checkLine(sc);
    return sc.valid === true ? `공장 규칙 검사 통과${c ? ` · ${c}` : ''}` : c;
  });
  // 적용 여부는 서버 말 그대로 — AI 가 옮긴 칸이 있는데 러너가 쓰지 않으면 "기록만"(옮긴 칸이 없으면 덧붙이지 않는다).
  const appliedText = $derived.by(() => {
    if (!sc) return null;
    if (sc.after === null) return sc.after_blank_reason ?? '조정 없음';
    if (sc.applied) return sc.applied_text ?? '러너가 AI 조정 수치로 진입';
    return sc.changed.length ? `기록만 — ${sc.applied_text ?? '러너는 지금 시나리오 수치로 진입'}` : sc.applied_text;
  });
</script>

{#snippet retry()}{#if onretry}<button type="button" class="more" onclick={onretry}>다시</button>{/if}{/snippet}

{#snippet history(lines: { session: string; verdict: string; line: string; hint: string | null }[], note: string | null)}
  <section class="grp" aria-label="이력">
    <h4>이력</h4>
    {#if note}<p class="note">{note}{#if note.startsWith('이력을 받지 못함')} {@render retry()}{/if}</p>{/if}
    <ul class="hist">
      {#each lines as h (h.session)}
        <li><span class="tnum hs">{h.session}</span><span class="hv">{h.verdict}</span><span class="hl" use:tip={[h.hint, h.line].filter(Boolean).join(' — ')}>{h.line}</span></li>
      {/each}
    </ul>
  </section>
{/snippet}

{#if pick.kind === 'pending'}
  <SkLines lines={5} />
{:else if pick.kind === 'error'}
  <p class="note">AI 판단을 받지 못함 — {pick.text} {@render retry()}</p>
{:else if pick.kind === 'none'}
  <section class="grp" aria-label="판정">
    <h4>판정 · 신뢰</h4>
    <p class="one">{pick.head}</p>
    {#each pick.lines as l (l.k)}<p class="note" use:tip={l.hint}><span class="tnum k">{l.k}</span> {l.t}</p>{/each}
  </section>
  <p class="note">근거 · 반대 근거 · 위험 · 조정 · 지켜볼 조건 · PM 메모: 검수 기록 없음</p>
  {@render history(pick.history, null)}
{:else}
  {#if pick.context}<p class="note ctx">{pick.context}</p>{/if}
  {#if detail.pending}
    <SkLines lines={6} />
  {:else if !d}
    <p class="note">AI 검수 상세를 받지 못함 — {detail.error ?? '서버가 상세를 보내지 않음'} {@render retry()}</p>
  {:else if !rv}
    <section class="grp" aria-label="판정">
      <h4>판정 · 신뢰</h4>
      <p class="one">{d.review_blank_reason ?? pick.setup.observe?.text ?? 'AI 판정 없음'}</p>
    </section>
  {:else}
    <section class="grp" aria-label="판정 · 신뢰">
      <h4><span>판정 · 신뢰</span>{#if rv.decided_at}<span class="r tnum">{kstHm(rv.decided_at, now.minute)} 분석</span>{/if}</h4>
      <p class="verdict">
        <span class="g">{rv.grade ? say('aiGrade', rv.grade) : '판정 없음'}{rv.rank !== null ? ` ${rv.rank}위` : ''}</span>
        {#if rv.confidence}<span class="sep">·</span><span>신뢰 {say('aiConfidence', rv.confidence)}</span>{/if}
        {#if rv.agreement}<span class="sep">·</span><span>{say('aiAgreement', rv.agreement)}</span>{/if}
      </p>
      {#if rv.one_line}<p class="one">{rv.one_line}</p>{/if}
      {#if rv.demotion && rv.demotion.by !== 'PM'}<p class="note">{rv.demotion.label}{#if rv.demotion.failures.length} — {rv.demotion.failures.map((f) => f.text).join(' · ')}{/if}</p>{/if}
      {#if rv.agreement_note}<SentenceLine sentence={rv.agreement_note} head="봇과 비교:" />{/if}
      <p class="note">
        {setupText(pick.setup)} 기준{#if rv.horizon} · 보유 {say('aiHorizon', rv.horizon)}{/if} · {d.session.slice(5)} 세션{#if rv.scenario_changed} · 분석 뒤 시나리오가 바뀜{/if}
      </p>
    </section>

    <section class="grp" aria-label="근거">
      <h4><span>근거</span><span class="r">{rv.sections.thesis.length}</span></h4>
      {#each rv.sections.thesis as s, i (i)}<SentenceLine sentence={s} />{/each}
      {#if !rv.sections.thesis.length}<p class="note">AI 가 근거 문장을 남기지 않음</p>{/if}
      {#if more.length}
        <button type="button" class="more" aria-expanded={moreOpen} onclick={() => (moreOpen = !moreOpen)}>{more.map(([k, l]) => `${k} ${l.length}`).join(' · ')}</button>
        {#if moreOpen}
          {#each more as [k, l] (k)}
            <p class="mgh">{k}</p>
            {#each l as s, i (i)}<SentenceLine sentence={s} />{/each}
          {/each}
        {/if}
      {/if}
    </section>

    <section class="grp" aria-label="반대 근거">
      <h4><span>반대 근거</span><span class="r">{rv.sections.bear_case.length}</span></h4>
      {#each rv.sections.bear_case as s, i (i)}<SentenceLine sentence={s} />{/each}
      {#if !rv.sections.bear_case.length}<p class="note">AI 가 반대 근거를 남기지 않음</p>{/if}
    </section>

    <section class="grp" aria-label="위험">
      <h4>위험</h4>
      {#if rv.earnings?.line}<p class="earn" class:bad={rv.earnings.bad === true}>{rv.earnings.line}</p>{/if}
      {#each rv.event_risk as e, i (i)}<SentenceLine sentence={e.sentence} head="{eventHead(e.kind, e.days_to_event)}:" tone="warn" />{/each}
      {#if !rv.event_risk.length}<p class="note">AI 가 짚은 일정 위험 없음</p>{/if}
      {#if rv.inputs_unread > 0}<p class="note">AI 가 읽지 못한 자료 {rv.inputs_unread}건</p>{/if}
    </section>

    {#if sc}
      <section class="grp" aria-label="조정">
        <h4><span>조정</span><span class="r">{sc.after !== null && sc.changed.length ? 'AI 조정 있음' : 'AI 조정 없음'}</span></h4>
        <dl class="adj">
          {#each adj as c (c.label)}
            <div class:chg={c.changed}><dt>{c.label}</dt><dd class="tnum">{#if c.changed}<s>{c.before}</s> → {c.after}{:else}{c.before}{/if}</dd></div>
          {/each}
        </dl>
        <p class="note">{[checkText, appliedText].filter(Boolean).join(' · ')}{#if sc.before.expiry_at} · 시나리오 유효 {kstHm(sc.before.expiry_at, now.minute)}까지{/if}</p>
        {#if sc.changed_since_review}<p class="note">검수 뒤 시나리오가 바뀜 — 위 지금 값은 바뀐 시나리오</p>{/if}
        {#if sc.reason}<SentenceLine sentence={sc.reason} head="AI 가 둔 까닭:" />{/if}
        {#if rv.sections.invalidation.length}
          <button type="button" class="more" aria-expanded={wrongOpen} onclick={() => (wrongOpen = !wrongOpen)}>이 판단이 틀렸다고 볼 조건 {rv.sections.invalidation.length}</button>
          {#if wrongOpen}{#each rv.sections.invalidation as s, i (i)}<SentenceLine sentence={s} />{/each}{/if}
        {/if}
      </section>
    {/if}

    <section class="grp" aria-label="지켜볼 조건">
      <h4><span>지켜볼 조건</span><span class="r">{rv.sections.watch.length}</span></h4>
      {#each rv.sections.watch as s, i (i)}<SentenceLine sentence={s} />{/each}
      {#if !rv.sections.watch.length}<p class="note">AI 가 지켜볼 조건을 남기지 않음</p>{/if}
    </section>

    <section class="grp" aria-label="PM 메모">
      <h4>PM 메모</h4>
      {#if rv.pm?.reason}
        <SentenceLine sentence={rv.pm.reason} head={rv.demoted_by_pm ? '관심으로 내림:' : ''} />
      {:else}
        <p class="note">{rv.pm_blank_reason ?? 'PM 검토 기록 없음'}</p>
      {/if}
    </section>
  {/if}
  {@render history(pick.history, pick.historyNote)}
{/if}

<style>
  .grp {
    display: grid;
    min-width: 0;
  }

  h4 {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    margin: 0 0 4px;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
  }

  .r {
    font-weight: 400;
  }

  .note {
    margin: 4px 0 0;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .earn {
    margin: 0 0 4px;
    font-size: var(--fs-12);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .earn.bad {
    color: var(--warn);
  }

  .note .k {
    color: var(--ink2);
  }

  .ctx {
    margin: 0;
    color: var(--ink2);
  }

  .verdict {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 8px;
    margin: 0;
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .g {
    color: var(--ink);
  }

  .sep {
    color: var(--line2);
  }

  .one {
    margin: 4px 0 0;
    font-size: var(--fs-16);
    line-height: 1.45;
    color: var(--ink);
    text-wrap: balance;
    overflow-wrap: anywhere;
  }

  .more {
    justify-self: start;
    min-height: 28px;
    margin-top: 4px;
    padding: 0;
    border: 0;
    background: none;
    font: inherit;
    font-size: var(--fs-12);
    color: var(--ink2);
    cursor: pointer;
  }

  .more:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  .mgh {
    margin: 8px 0 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .adj {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 8px 16px;
    margin: 0;
  }

  .adj dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .adj dd {
    margin: 2px 0 0;
    font: var(--fs-14) var(--f-mono);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .adj .chg dd {
    color: var(--ink);
  }

  .adj s {
    color: var(--ink3);
  }

  .hist {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .hist li {
    display: grid;
    grid-template-columns: 44px auto minmax(0, 1fr);
    column-gap: 12px;
    align-items: baseline;
    padding: 6px 0;
    border-top: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  .hs {
    color: var(--ink3);
  }

  .hv {
    color: var(--ink);
    white-space: nowrap;
  }

  .hl {
    color: var(--ink2);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  @container stock-detail (max-width: 440px) {
    .adj {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }

    .hist li {
      grid-template-columns: 44px minmax(0, 1fr);
    }

    .hl {
      grid-column: 2;
    }
  }
</style>
