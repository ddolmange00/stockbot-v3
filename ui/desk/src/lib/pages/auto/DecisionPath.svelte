<script lang="ts">
  /**
   * 판단 경로(STR-32 WP9) — 후보 서랍 맨 위 구획: 플레이북 · 무장 · 확인 조건 · 지연(사실 → 결정 → 주문) · 다음 판단을 막는 사실.
   * 값은 러너 기록 그대로(`decisionPath.ts`), 러너가 아직 내지 않는 값은 계약 공백(ContractGap)으로 — 0·"-" 로 채우지 않는다.
   * 게이트 미리보기는 같은 시장 30초 안의 답을 GateNow 와 나눠 쓴다(같은 판독).
   */
  import type { RuntimeCandidateData, RuntimeMarket } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Condition from '../../widgets/Condition.svelte';
  import Term from '../../widgets/Term.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import { decisionPath, msText } from './decisionPath';
  import { GRADE_MEANING, cardBasis, indicatorLines, scoreLine, storyLines, storyMissing } from './scoreCard';
  import { GatesNow } from './gatesNow.svelte';

  let { candidate, market }: { candidate: RuntimeCandidateData; market: RuntimeMarket | null } = $props();

  const gates = new GatesNow();
  const beat = $derived(`${market}|${Math.floor(now.ms / 60_000)}`);
  $effect(() => {
    void beat;
    if (market) gates.load(market);
  });

  const v = $derived(decisionPath(candidate, gates.of(candidate.candidate.candidate_id)));
  const stamp = (iso: string | null) => (iso ? kstStamp(iso, now.minute) : '—');
  /** ns 각인 → 화면 시각(밀리초 아래는 버림 — 글자는 분 단위, 툴팁에 원 ns). */
  const nsStamp = (ns: string | null) => (ns && /^\d+$/.test(ns) ? kstStamp(new Date(Number(BigInt(ns) / 1_000_000n)).toISOString(), now.minute) : '—');
  const latencyTip = $derived.by(() => {
    const l = v.latency.value;
    if (!l) return null;
    return [
      `${l.link_kind} · ${l.link_id}`,
      `사실 ${nsStamp(l.fact_at_ns)} (${l.fact_at_ns ?? '각인 없음'})`,
      `결정 ${nsStamp(l.decided_at_ns)} (${l.decided_at_ns ?? '각인 없음'})`,
      `주문 ${nsStamp(l.order_at_ns)} (${l.order_at_ns ?? '각인 없음'})`,
      '러너가 결정 링크에 각인한 시각끼리의 차 — STR-32 §5',
    ].join('\n');
  });
</script>

<h3>판단 경로 <span class="dim">STR-32 · 러너 기록 그대로</span></h3>
<dl class="kv">
  <div>
    <dt>플레이북</dt>
    <dd>
      {#if v.playbook.code}<Term domain="playbook" code={v.playbook.code} />{:else if v.playbook.gap}<ContractGap field={v.playbook.gap.field} reason={v.playbook.gap.reason} />{/if}
      <span class="dim">패키지 <span class="mono">{v.playbook.package}</span> · 범위 <span class="mono">{v.playbook.scope}</span></span>
    </dd>
  </div>
  {#if v.score.card}
    <div>
      <dt>점수·등급</dt>
      <dd>
        <span class="tnum" use:tip={[...indicatorLines(v.score.card), ...storyLines(v.score.card)].join('\n')}>{scoreLine(v.score.card)}</span>
        {#if storyMissing(v.score.card)}<span class="dim">{storyMissing(v.score.card)}</span>{/if}
        <span class="dim">{cardBasis(v.score.card)} · {GRADE_MEANING}</span>
      </dd>
    </div>
  {:else if v.score.why}
    <div><dt>점수·등급</dt><dd class="dim">{v.score.why}</dd></div>
  {:else if v.score.gap}<ContractGap field={v.score.gap.field} reason={v.score.gap.reason} />{/if}
  <div>
    <dt>무장</dt>
    <dd>
      <Term domain="candidateState" code={v.armed.state} />{#if v.armed.entry_state} · <Term domain="entryState" code={v.armed.entry_state} />{/if}
      <ContractGap field={v.armed.gap.field} reason={v.armed.gap.reason} compact />
    </dd>
  </div>
  <div>
    <dt>확인 조건</dt>
    <dd>
      {#if v.confirm.last}
        {@const r = v.confirm.last}
        <span>마지막 미진입 판정 {stamp(r.decided_at)} · {#each r.reasons as reason, j (reason)}{j > 0 ? ' · ' : ''}<Term domain="noTrade" code={reason} />{/each}{#if r.missing_condition} · 빠진 조건 <Condition text={r.missing_condition} />{/if} · 데이터 <Term domain="dataQuality" code={r.data_quality} /></span>
      {:else}
        <span class="dim">미진입 판정 기록 없음</span>
      {/if}
      {#if v.confirm.last_why_not}<span class="line">러너 표지 <Term domain="noTrade" code={v.confirm.last_why_not} /></span>{/if}
      <ContractGap field={v.confirm.gap.field} reason={v.confirm.gap.reason} compact />
    </dd>
  </div>
  {#if v.latency.value}
    {@const l = v.latency.value}
    <div>
      <dt>지연</dt>
      <dd>
        <span class="tnum" use:tip={latencyTip}>사실 → 결정 {msText(l.fact_to_decision_ms)} · 결정 → 주문 {msText(l.decision_to_order_ms)}</span>
        <span class="dim">러너 각인 · 결정 {nsStamp(l.decided_at_ns)}</span>
      </dd>
    </div>
  {:else if v.latency.gap}<ContractGap field={v.latency.gap.field} reason={v.latency.gap.reason} />{/if}
  {#if v.recorded}
    <div>
      <dt>기록만 한 값</dt>
      <dd>
        {#if v.recorded.items.length}
          {#each v.recorded.items as it (it.label)}<span class="line" use:tip={`${it.label} = ${it.value} · 마지막 자본 결정 ${v.recorded.link_id}`}><Term domain="capitalRecorded" code={it.label} /> <span class="tnum">{it.value}</span></span>{/each}
        {:else}
          <span class="dim">마지막 자본 결정에 기록만 한 값 없음</span>
        {/if}
        <span class="dim">거르지 않음 — 측정용 기록이지 거절 사유가 아님</span>
      </dd>
    </div>
  {/if}
  <div>
    <dt>다음 판단을 막는 것</dt>
    <dd>
      {#if v.blockers.lines.length}
        {#each v.blockers.lines as line, i (i)}<span class="line">{line}</span>{/each}
      {:else}
        <span class="dim">서버 기록 중 막는 사실 없음</span>
      {/if}
      <ContractGap field={v.blockers.gap.field} reason={v.blockers.gap.reason} compact />
    </dd>
  </div>
</dl>

<style>
  h3 {
    margin: 18px 0 8px;
    padding-top: 12px;
    border-top: 1px solid var(--line);
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
  }

  h3 .dim {
    margin-left: 6px;
    font-weight: 400;
  }

  .kv {
    display: grid;
    margin: 0;
  }

  .kv div {
    display: grid;
    grid-template-columns: 128px minmax(0, 1fr);
    gap: 12px;
    padding: 6px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  dt {
    color: var(--ink3);
  }

  dd {
    margin: 0;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .dim {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .line {
    display: block;
  }

  .mono {
    font-family: var(--f-mono);
  }
</style>
