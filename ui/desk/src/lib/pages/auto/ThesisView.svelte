<script lang="ts">
  /**
   * 로트의 논지(Z5 · P-03, 2026-10-08 러너 진실 블록) — 서버 `thesis` 그대로: 러너 관리 기록(ManageMemory)과 이 로트를 연 후보
   * 기록. 화면은 판정을 만들지 않는다(단계·주시 레벨·무효화 확인·청산 사유는 러너가 기록한 값). 관리 기록을 못 읽으면 그 사유.
   * `compact` = Z5 표 한 칸(단계 · 본 세션 · 고점), 아니면 P-03 전체.
   */
  import type { Thesis } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Term from '../../widgets/Term.svelte';
  import { decimalText } from './view';
  import { reasonText } from '../../blank';

  let { thesis, compact = false }: { thesis: Thesis | null; compact?: boolean } = $props();

  /** 러너 관리 단계(stock_position LadderStage). */
  const STAGE: Record<string, string> = { INITIAL_RISK: '초기 위험(1차 익절 전)', TP1_LOCKED: '1차 익절 뒤(본전 손절)', RUNNER: '러너(추적 손절)' };
  /** 주시 레벨 종류(§4-1 focus LevelKind). */
  const FOCUS: Record<string, string> = {
    HARD_STOP: '손절선(H)',
    INVALIDATION: '무효화선(X)',
    LADDER: '사다리 다리',
    TAKE_PROFIT: '익절 단계',
    TRIGGER: '트리거(본 진입)',
    ZONE_BOUNDARY: '존 경계',
  };
  /** 재무장이 끝난 사유(§4-1, 러너 관리 기록 코드). */
  const REARM_OFF: Record<string, string> = {
    KILL: 'kill 이 걸렸던 로트 — 해제 뒤에도 다시 걸지 않음',
    SCENARIO_CLOSED: '시나리오가 닫혀 다시 걸지 않음',
  };
  const price = (v: string | null) => (v === null ? '—' : decimalText(v));
</script>

{#if thesis === null}
  <span class="dim">—</span>
{:else if !thesis.memory}
  <span class="dim" use:tip={thesis.blank_reason}>관리 기록 판독 불가{compact ? '' : ` — ${reasonText(thesis.blank_reason)}`}</span>
{:else if compact}
  {@const m = thesis.memory}
  <span class="cmp" use:tip={m.contradicted ? '러너 관리 기록에 모순 표시' : null}>
    {STAGE[m.stage ?? ''] ?? m.stage ?? '—'}{#if m.starter} · 선발{/if} · {m.sessions_seen ?? '—'}세션{#if m.x_exit} · <b>{say('exitClass', m.x_exit, m.x_exit)}</b>{/if}{#if m.contradicted} · <b>모순</b>{/if}{#if m.ca_refused} · <b>기업행동 반영 거절</b>{:else if m.ca_suspect_since} · <b>기업행동 의심</b>{/if}
  </span>
{:else}
  {@const m = thesis.memory}
  {@const s = thesis.scenario}
  <dl class="th">
    <div><dt>관리 단계</dt><dd>{STAGE[m.stage ?? ''] ?? m.stage ?? '—'}{#if m.starter} · 선발 로트{/if}</dd></div>
    <div><dt>진입일 · 본 세션 · 보유 봉</dt><dd class="tnum">{m.entry_date ?? '—'} · {m.sessions_seen ?? '—'}세션 · {m.bars_held ?? '—'}봉</dd></div>
    <div><dt>보유 중 고점</dt><dd class="tnum">{price(m.high_water)}</dd></div>
    <div><dt>진입 때 ATR · 목표 · 구조 저점</dt><dd class="tnum">{price(m.atr_at_entry)} · {price(m.target_at_entry)} · {price(m.entry_structure_lo)}</dd></div>
    <div><dt>위험 기준가</dt><dd class="tnum">{price(m.risk_anchor)}</dd></div>
    <div><dt>구조 아래 연속</dt><dd class="tnum">{m.below_streak ?? '—'}회</dd></div>
    {#if m.focus.length}
      <div><dt>주시 레벨</dt><dd class="tnum">{m.focus.map((f) => `${FOCUS[f.kind] ?? f.kind} ${price(f.level)}`).join(' · ')}</dd></div>
    {/if}
    {#if m.x_confirm}
      {@const x = m.x_confirm}
      <div><dt>무효화 확인</dt><dd class="tnum">{x.date ?? '—'} · {x.broken ? '이탈' : '유지'} · 선 {price(x.price)} · 종가 {price(x.actual_close)}{#if x.closes_before !== null} · 앞선 종가 {x.closes_before}회{/if}</dd></div>
    {/if}
    {#if m.x_not_ready}<div><dt>무효화 판정 대기</dt><dd class="tnum">{m.x_not_ready}</dd></div>{/if}
    {#if m.x_exit}<div><dt>정해진 청산 사유</dt><dd>{say('exitClass', m.x_exit, m.x_exit)}</dd></div>{/if}
    {#if m.ladder_wait_sessions !== null}<div><dt>사다리 대기</dt><dd class="tnum">{m.ladder_wait_sessions}세션</dd></div>{/if}
    {#if m.ladder_legs.length}
      <!-- §4-1 재무장 — 보낸 날과 취소로 끝난 시각(장 마감 뒤 끝난 DAY 다리만 다음 거래일에 다시 건다 — 러너 규칙, 화면은 기록만). -->
      <div>
        <dt>사다리 다리</dt>
        <dd class="tnum">
          {#each m.ladder_legs as l, i (l.intent_id)}{i ? ' · ' : ''}<span use:tip={l.intent_id}>보냄 {l.sent_on ?? '—'}{#if l.ended_at} → 끝 {kstStamp(l.ended_at, now.minute)}{/if}</span>{/each}
        </dd>
      </div>
    {/if}
    {#if m.ladder_horizon}<div><dt>다리 시한(Horizon)</dt><dd class="tnum">{kstStamp(m.ladder_horizon, now.minute)}</dd></div>{/if}
    {#if m.rearm_off}<div><dt>재무장</dt><dd>{REARM_OFF[m.rearm_off] ?? m.rearm_off}</dd></div>{/if}
    {#if m.ca_refused}<div><dt>기업행동</dt><dd><b>반영 거절 — 경보</b>(다음 반영 때 풀림)</dd></div>{/if}
    {#if m.ca_suspect_since}<div><dt>기업행동 의심</dt><dd class="tnum">{kstStamp(m.ca_suspect_since, now.minute)}부터 — 로트가 받지 않은 분할·병합 모양의 가격</dd></div>{/if}
    {#if m.contradicted}<div><dt>모순</dt><dd><b>러너 관리 기록에 모순 표시</b></dd></div>{/if}
    {#if s}
      <div>
        <dt>연 후보</dt>
        <dd>
          {#if s.state}<Term domain="candidateState" code={s.state} />{#if s.entry_state} · <Term domain="entryState" code={s.entry_state} />{/if}{#if s.terminal_reason} · <Term domain="terminal" code={s.terminal_reason} />{/if}{:else}<span class="dim">{s.blank_reason ?? '후보 기록 없음'}</span>{/if}
          {#if s.ended_at} · 종결 {kstStamp(s.ended_at, now.minute)}{/if}
          <span class="dim tnum"> · 시나리오 판 {s.scenario_revision ?? '—'}(진입 때 {s.pinned_revision ?? '—'})</span>
        </dd>
      </div>
    {/if}
  </dl>
  <p class="dim">러너 관리 기록(ManageMemory) 그대로 — 화면은 판정하지 않음</p>
{/if}

<style>
  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .cmp {
    font-size: var(--fs-12);
    color: var(--ink2);
    white-space: nowrap;
  }

  .th {
    display: grid;
    gap: 2px;
    margin: 0;
  }

  .th div {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 4px 0;
    border-bottom: 1px solid var(--line);
  }

  dt {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  dd {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink);
    text-align: right;
  }
</style>
