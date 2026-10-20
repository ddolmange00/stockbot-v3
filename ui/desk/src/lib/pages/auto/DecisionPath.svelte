<script lang="ts">
  /**
   * 판단 경로(STR-32 WP9) — 후보 서랍 맨 위 구획. 정민님 10-20 "글만 덕지덕지라서 뭐라는거야": 줄마다 짧은 상태 말 하나, 긴 사유 ·
   * 출처 · 원 코드는 툴팁. 순서 = 지금 상태(서랍 머리의 레인 · 진입 상태 → 등급 · 플레이북) → 막는 것 → 다음에 볼 조건 → 지연 · 기록만.
   * 같은 사실은 한 번만(미진입 사유 = why_not 표지 · 데이터 품질은 막는 것에만).
   * 값은 러너 기록 그대로(`decisionPath.ts`), 러너가 아직 내지 않는 값은 계약 공백(ContractGap — 그리지 않고 목록에 등록).
   * 등급은 자본 결정 카드(`score_card`)가 먼저, 없으면 같은 후보의 러너 목록 카드(`ui.lists.v1` `grade` — 트리거 전 미리보기, `listGrade.ts`).
   * 게이트 미리보기는 같은 시장 30초 안의 답을 GateNow 와 나눠 쓴다(같은 판독).
   */
  import type { RuntimeCandidateData, RuntimeMarket } from '../../data/runtime';
  import { headClause } from '../../blank';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Condition from '../../widgets/Condition.svelte';
  import Term from '../../widgets/Term.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import { listsQuery } from '../discover/listsQuery.svelte';
  import { decisionPath, msText, type Blocker } from './decisionPath';
  import { listGradeCell, listRowOf } from './listGrade';
  import { GRADE_MEANING, cardBasis, indicatorLines, scoreLine, storyLines, storyMissing } from './scoreCard';
  import { GatesNow } from './gatesNow.svelte';

  let { candidate, market }: { candidate: RuntimeCandidateData; market: RuntimeMarket | null } = $props();

  const gates = new GatesNow();
  const beat = $derived(`${market}|${Math.floor(now.ms / 60_000)}`);
  $effect(() => {
    void beat;
    if (market) gates.load(market);
  });
  // 러너 목록 카드(등급) — 서랍을 열 때 한 번(1분 안에 받은 답이 있으면 그것).
  $effect(() => {
    if (market) listsQuery.ensure(market);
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

  const lists = $derived(market && listsQuery.env[market]?.data.market === market ? listsQuery.env[market]!.data : null);
  const listCell = $derived(market ? listGradeCell(lists, listsQuery.error[market], candidate.candidate.candidate_id) : null);
  const listRow = $derived(listRowOf(lists, candidate.candidate.candidate_id));

  /** 등급 줄 — 자본 결정 카드 → 목록 카드 → 서버 사유 머리말(전체는 툴팁). */
  const grade = $derived.by((): { text: string; tip: string | null; dim: boolean } => {
    const card = v.score.card;
    if (card) {
      const head = [`등급 ${card.grade}`, card.risk_tier === null ? null : `위험 단계 ×${card.risk_tier}`].filter(Boolean).join(' · ');
      const lines = ['자본 결정 카드', scoreLine(card), storyMissing(card), cardBasis(card), GRADE_MEANING, ...indicatorLines(card), ...storyLines(card)];
      return { text: head, tip: lines.filter(Boolean).join('\n'), dim: false };
    }
    const why = v.score.why ? `자본 결정 카드 — ${v.score.why}` : null;
    if (listCell?.grade) {
      const basis = listRow?.score_basis === 'PREVIEW' ? ' · 미리보기' : '';
      return { text: `등급 ${listCell.grade}${basis}`, tip: [listCell.tip, why].filter(Boolean).join('\n'), dim: false };
    }
    if (v.score.why) {
      const c = headClause(v.score.why);
      return { text: c.head, tip: [c.tip, listCell?.tip ? `러너 목록 카드 — ${listCell.tip}` : null].filter(Boolean).join('\n') || null, dim: true };
    }
    return { text: '—', tip: listCell?.tip ?? null, dim: true };
  });

  const blockerTip = (b: Blocker) => [b.at ? `${stamp(b.at)} 판정` : null, b.tip].filter(Boolean).join(' · ') || null;
</script>

<h3><span use:tip={'STR-32 · 러너 기록 그대로 — 값은 러너 기록, 화면은 옮기기만'}>판단 경로</span></h3>
<dl class="kv">
  <div>
    <dt>등급</dt>
    <dd class="tnum" class:dim={grade.dim}><span use:tip={grade.tip}>{grade.text}</span></dd>
  </div>
  {#if v.score.gap}<ContractGap field={v.score.gap.field} reason={v.score.gap.reason} />{/if}
  <div>
    <dt>플레이북</dt>
    <dd>
      {#if v.playbook.code}
        <span use:tip={`패키지 ${v.playbook.package} · 범위 ${v.playbook.scope}`}><Term domain="playbook" code={v.playbook.code} /></span>
      {:else}
        <span class="dim mono" use:tip={`범위 ${v.playbook.scope} — 러너 후보에 플레이북 없음`}>{v.playbook.package}</span>
        {#if v.playbook.gap}<ContractGap field={v.playbook.gap.field} reason={v.playbook.gap.reason} />{/if}
      {/if}
    </dd>
  </div>
  <ContractGap field={v.armed.gap.field} reason={v.armed.gap.reason} />
  <div>
    <dt>막는 것</dt>
    <dd>
      {#each v.blockers.lines as b, i (i)}<span class="line" use:tip={blockerTip(b)}>{b.text}</span>{:else}<span class="dim" use:tip={'서버 기록(게이트 미리보기 · 미진입 판정 · 기준가) 중 막는 사실 없음'}>없음</span>{/each}
      <ContractGap field={v.blockers.gap.field} reason={v.blockers.gap.reason} />
    </dd>
  </div>
  <div>
    <dt>다음에 볼 조건</dt>
    <dd>
      {#if v.confirm.last?.missing_condition}
        <Condition text={v.confirm.last.missing_condition} short />
      {:else if v.confirm.last}
        <span class="dim" use:tip={`마지막 미진입 판정 ${stamp(v.confirm.last.decided_at)}`}>빠진 조건 기록 없음</span>
      {:else}
        <span class="dim">미진입 판정 기록 없음</span>
      {/if}
      <ContractGap field={v.confirm.gap.field} reason={v.confirm.gap.reason} />
    </dd>
  </div>
  {#if v.latency.value}
    {@const l = v.latency.value}
    <div>
      <dt>지연</dt>
      <dd class="tnum"><span use:tip={latencyTip}>사실 → 결정 {msText(l.fact_to_decision_ms)} · 결정 → 주문 {msText(l.decision_to_order_ms)}</span></dd>
    </div>
  {:else if v.latency.gap}<ContractGap field={v.latency.gap.field} reason={v.latency.gap.reason} />{/if}
  {#if v.recorded && v.recorded.items.length}
    <div>
      <dt><span use:tip={`마지막 자본 결정 ${v.recorded.link_id} — 거르지 않음, 측정용 기록이지 거절 사유가 아님`}>기록만 한 값</span></dt>
      <dd>
        {#each v.recorded.items as it (it.label)}<span class="line" use:tip={`${it.label} = ${it.value}`}><Term domain="capitalRecorded" code={it.label} /> <span class="tnum">{it.value}</span></span>{/each}
      </dd>
    </div>
  {/if}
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

  .kv {
    display: grid;
    margin: 0;
  }

  .kv div {
    display: grid;
    grid-template-columns: 112px minmax(0, 1fr);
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
  }

  .line {
    display: block;
  }

  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-13);
  }
</style>
