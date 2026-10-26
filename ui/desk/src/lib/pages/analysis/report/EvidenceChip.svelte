<script lang="ts" module>
  import type { TransitionConfig } from 'svelte/transition';
  import { reducedMotion } from '../../../shell/motion';

  /** 펼침 — 줄 높이 0fr → 1fr 180ms(§10 드로어와 같은 시간·곡선), 모션 줄이기면 즉시. */
  export function unfold(_node: Element): TransitionConfig {
    if (reducedMotion()) return { duration: 0 };
    return { duration: 180, easing: (t) => 1 - Math.pow(1 - t, 5), css: (t) => `grid-template-rows:${t}fr` };
  }
</script>

<script lang="ts">
  /**
   * 근거 칩 하나(§6 "문장마다 근거 칩 — 라벨·표시값·등급·출처·시각") — `라벨 · 값 · 등급`. 누르거나 Enter 면 아래 줄로 펼쳐 출처(공용 사전
   * `source` 에 있으면 그 말) · 가용 시각(KST) · 등급의 뜻 · 입력 · 원문 링크를 보인다. 값·등급·출처는 묶음 빌더가 정한 그대로다.
   * 근거 목록에 없는 id(서버가 형식 결함으로 뺀 것 포함)는 흐린 원문 id + "근거 목록에 없는 id".
   * `fixed` = 펼친 채로(표 칸을 고른 뒤 표 아래 한 줄) — 접는 단추가 없다.
   */
  import type { ReportEvidence } from '../../../data/companyReport';
  import { kstStamp } from '../../../format';
  import { term } from '../../../glossary';
  import { evidenceLabel, reportSay } from '../../../glossary-report';
  import { now } from '../../../now.svelte';
  import { tip } from '../../../shell/tooltip.svelte';

  let { id, evidence, fixed = false }: { id: string; evidence: ReadonlyMap<string, ReportEvidence>; fixed?: boolean } = $props();

  const uid = $props.id();
  const ev = $derived(evidence.get(id) ?? null);
  let open = $state(false);
  const shown = $derived(fixed || open);
  const grade = $derived(ev ? reportSay('grade', ev.grade) : null);
  const meaning = $derived(ev ? reportSay('gradeMeaning', ev.grade) : null);
  const gradeTip = $derived(meaning ? (meaning.known ? `등급 ${meaning.code} — ${meaning.text}` : `등급 ${meaning.code} — 용어집에 아직 없는 등급`) : null);
  const source = $derived.by(() => {
    if (!ev) return null;
    const t = term('source', ev.source);
    return t?.known ? t.text : ev.source;
  });
  const input = $derived(ev ? reportSay('input', ev.input) : null);
  const label = $derived(ev ? evidenceLabel(ev) : null);
</script>

{#if ev && grade}
  {#if fixed}
    <span class="chip static"><span class="lab" class:unknown={label?.category ? !label.category.known : false}>{label?.text ?? ev.label}</span><span class="dot" aria-hidden="true">·</span><span class="val tnum">{ev.display}</span><span class="dot" aria-hidden="true">·</span><span class="grade" class:unknown={!grade.known} use:tip={gradeTip}>{grade.text}</span></span>
  {:else}
    <button type="button" class="chip" aria-expanded={open} aria-controls="{uid}-more" onclick={() => (open = !open)} use:tip={gradeTip}>
      <span class="lab" class:unknown={label?.category ? !label.category.known : false}>{label?.text ?? ev.label}</span><span class="dot" aria-hidden="true">·</span><span class="val tnum">{ev.display}</span><span class="dot" aria-hidden="true">·</span><span class="grade" class:unknown={!grade.known}>{grade.text}</span>
    </button>
  {/if}
  {#if shown}
    <span class="more" id="{uid}-more" transition:unfold>
      <span class="in">
        <span class="k">출처</span><span class="v">{source}</span>
        <span class="k">시각</span><span class="v tnum">{kstStamp(ev.available_at, now.ms)}</span>
        {#if meaning}<span class="k">등급</span><span class="v" class:unknown={!meaning.known}>{meaning.known ? `${meaning.code} · ${meaning.text}` : meaning.code}</span>{/if}
        {#if input}<span class="k">입력</span><span class="v" class:unknown={!input.known}>{input.text}</span>{/if}
        {#if label?.category}<span class="k">분류</span><span class="v" class:unknown={!label.category.known}>{label.category.known ? label.category.text : '용어집에 아직 없는 분류'}</span>{/if}
        {#if ev.source_url}<a class="link" href={ev.source_url} target="_blank" rel="noopener noreferrer">원문 열기</a>{/if}
      </span>
    </span>
  {/if}
{:else}
  <span class="missing" use:tip={'근거 목록에 없는 id — 서버 근거 목록에서 찾지 못함'}>{id}</span>
{/if}

<style>
  .chip {
    display: inline;
    padding: 0;
    margin: 0 2px;
    font-size: var(--fs-12);
    line-height: inherit;
    color: var(--ink3);
    text-decoration: underline dotted;
    text-decoration-color: var(--line2);
    text-underline-offset: 3px;
    overflow-wrap: anywhere;
    transition: color var(--dur-hover) var(--ease);
  }

  button.chip:hover,
  button.chip[aria-expanded='true'] {
    color: var(--ink2);
  }

  .static {
    text-decoration: none;
    margin: 0;
  }

  .val {
    color: var(--ink2);
  }

  .dot {
    margin: 0 3px;
  }

  .grade {
    font-weight: 600;
  }

  .unknown {
    font-family: var(--f-mono);
    font-size: 0.92em;
    color: var(--ink2);
    font-weight: 400;
  }

  .more {
    display: grid;
    grid-template-rows: 1fr;
    margin: 2px 0 4px;
  }

  .in {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 6px;
    min-height: 0;
    overflow: hidden;
    padding-left: 8px;
    border-left: 1px solid var(--line2);
    font-size: var(--fs-12);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .k {
    color: var(--ink3);
  }

  .v + .k {
    margin-left: 6px;
  }

  .link {
    margin-left: 6px;
    color: var(--ink2);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .link:hover,
  .link:focus-visible {
    color: var(--ink);
  }

  .missing {
    font-family: var(--f-mono);
    font-size: var(--fs-12);
    color: var(--ink3);
    margin: 0 2px;
  }
  /* 폰(≤ 760px): 사전에 없는 코드 글자도 13px 아래로 줄이지 않는다. */
  @media (max-width: 760px) {
    .unknown {
      font-size: max(13px, 0.92em);
    }
  }
</style>
