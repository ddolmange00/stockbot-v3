<script lang="ts">
  /**
   * 봇 판단 절(2026-10-14 개편 — 옛 시나리오 탭 + 종목 요약의 계획 상세 · 러너 게이트 줄) — 이 종목에 대해 봇이 무엇을 기다리고 무엇을 했나.
   * 순서: 지금 계획 상세(손절·사다리·손익·만료 줄 + 펼침 — 요약 3줄은 첫 화면이 그린다) → 러너 게이트 지금 → 규칙 기반 전망(분석용 —
   * 옛 종합 전망의 패턴 · 시나리오 · 꿀종목 + 근거) → 열린 시나리오(러너 카드,
   * 없으면 [시나리오 보기] 분석용 요청) → 열린 후보·최근 종결 → 상태 전이 타임라인(후보 상태만) → 미진입 기록(접힘 — 미진입은 여기 한 곳,
   * 같은 후보·같은 사유가 연달으면 ×N 한 줄, 2026-10-18 DESK-1018 §3.4).
   * 값은 러너 원천(`ui.runtime_instrument.v1`)과 계획(`ui.symbol_plan.v1`) 그대로 — 판정을 만들지 않는다. 판단 층(de)의 기계 상태·마지막 결정 행·
   * 원자 참/거짓/모름(JudgeView, runtime 세대 26)은 이 절 맨 위의 봇 판단 표(G13, blocks/JudgeTable) — 마지막 결정과 기다리는 원자는
   * 판단 층 효과기가 결정마다 남긴 것(de c800a3a93), 기다림은 마지막으로 판단한 사건 기준.
   * 러너 원천을 못 읽었으면 아래 목록의 '없음'은 사실이 아니다 — 모름으로 쓴다.
   */
  import type { RequestError } from '../../../data/http';
  import type { BotEnvelope } from '../../../data/instrument';
  import type { FetchError } from '../../../data/protocol';
  import type { SymbolPlanData } from '../../../data/symbolPlan';
  import { kstStamp } from '../../../format';
  import { say } from '../../../glossary';
  import { now } from '../../../now.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import Term from '../../../widgets/Term.svelte';
  import Blank from '../../../widgets/state/Blank.svelte';
  import ContractGap from '../../../widgets/state/ContractGap.svelte';
  import ErrorState from '../../../widgets/state/ErrorState.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import JudgeTable from '../blocks/JudgeTable.svelte';
  import RuleOutlook from '../blocks/RuleOutlook.svelte';
  import PlanBlock from '../PlanBlock.svelte';
  import RunnerGateLine from '../RunnerGateLine.svelte';
  import ScenarioCard from '../ScenarioCard.svelte';
  import ScenarioOnDemand from '../ScenarioOnDemand.svelte';
  import { foldNoTrades } from '../noTradeFold';

  let {
    market,
    symbol,
    bot,
    error,
    pending,
    onretry,
    plan,
    planError = null,
    planPending = false,
    planSince = null,
    onplanretry,
    activeSlot = null,
  }: {
    market: 'KR' | 'US';
    symbol: string;
    bot: BotEnvelope | null;
    error: FetchError | null;
    pending: boolean;
    onretry: () => void;
    plan: SymbolPlanData | null;
    planError?: RequestError | null;
    planPending?: boolean;
    planSince?: number | null;
    onplanretry: () => void;
    /** 차트 레벨에 마우스가 올라간 시나리오 칸. */
    activeSlot?: string | null;
  } = $props();

  const b = $derived(bot?.data ?? null);
  const unread = $derived(b?.runtime_source.status === 'NOT_READY');
  const withoutCard = $derived(b ? b.open.filter((c) => !b.scenario_cards.some((card) => card.candidate.candidate_id === c.candidate_id)) : []);

  function openCandidate(id: string, e: Event) {
    overlays.open('drawer', { type: 'runtimeCandidate', id }, { returnFocus: e.currentTarget as HTMLElement });
  }

  function openPosition(id: string, e: Event) {
    overlays.open('drawer', { type: 'runtimePosition', id }, { returnFocus: e.currentTarget as HTMLElement });
  }
</script>

<div class="bot">
  {#if b}<JudgeTable rows={b.judge} why={b.judge_blank_reason} positions={b.positions} />{/if}
  <PlanBlock {plan} error={planError} pending={planPending} since={planSince} onretry={onplanretry} summarized />
  <RunnerGateLine {market} {symbol} />

  <h3>규칙 기반 전망 <span class="dim">분석용 — 러너와 같은 판정 함수, 주문·후보 등록 없음</span></h3>
  <RuleOutlook {market} {symbol} />

  {#if b}
    <div class="cols">
      <div class="col">
        <h3>열린 시나리오 <span class="dim">{b.runtime_source.status === 'READY' ? '러너' : (b.runtime_source.blank_reason ?? `러너 ${say('runtimeSource', b.runtime_source.status, b.runtime_source.status)}`)}</span></h3>
        {#each b.scenario_cards as card (card.slot)}
          <ScenarioCard {card} gaps={b.gaps} active={activeSlot === card.slot} />
        {:else}
          <Blank reason={b.scenario_blank_reason} compact />
          <ScenarioOnDemand {market} {symbol} />
        {/each}
        {#if b.scenario_cards_total_count > b.scenario_cards.length}
          <p class="dim">시나리오 {b.scenario_cards_total_count}건 중 카드 {b.scenario_cards.length}장 — 나머지는 아래 열린 후보</p>
        {/if}
        {#each b.gaps.filter((g) => g.field === 'evaluation_request' || g.field === 'scenario_revisions') as g (g.field)}
          <ContractGap field={g.field === 'evaluation_request' ? '평가 요청 상태' : '시나리오 개정 이력'} reason={g.reason} compact />
        {/each}
        <!-- 관리 칸(관리 프로필 · 강한 저항대 판단 — 정민님 10-18)은 오른쪽 레일의 '관리' 한 곳(10-19 변경 3: 한 사실은 한 곳) — 여기는 한 줄과 같은 서랍. -->
        {#each b.positions as lot (lot.position_id)}
          <p class="mline">
            관리 — 오른쪽 '관리' 칸{#if b.positions.length > 1} <span class="dim">(계좌 {lot.account_id} · 로트 {lot.lot_id})</span>{/if}
            <button type="button" class="lot" onclick={(e) => openPosition(lot.position_id, e)}>로트 자세히 →</button>
          </p>
        {:else}
          <p class="dim">보유 로트 없음 — 관리 프로필 · 저항대 판단은 보유 중에만</p>
        {/each}
      </div>

      <div class="col">
        <h3>열린 후보 · 최근 종결</h3>
        <ul class="rows">
          {#each [...withoutCard, ...b.closed] as c (c.candidate_id)}
            <li>
              <button type="button" onclick={(e) => openCandidate(c.candidate_id, e)}>
                <span class="st"><Term domain="candidateState" code={c.state} />{#if c.entry_state} · <Term domain="entryState" code={c.entry_state} />{/if}{#if c.terminal_reason} · <Term domain="terminal" code={c.terminal_reason} />{/if}</span>
                <span class="nm" use:tip={`구조 범위 ${c.structural_scope}`}><Term domain="strategy" code={c.strategy_id} /> · <Term domain="horizon" code={c.horizon} /></span>
                <span class="tm tnum">{c.ended_at ? `종결 ${kstStamp(c.ended_at, now.minute)}` : c.created_at ? `발견 ${kstStamp(c.created_at, now.minute)}` : ''}</span>
              </button>
            </li>
          {:else}
            <li class="dim">{unread ? '러너 기록을 읽지 못함' : '시나리오 없는 열린 후보·최근 종결 없음'}</li>
          {/each}
        </ul>
        {#if b.closed_total_count > b.closed.length}<p class="dim">종결 {b.closed_total_count}건 중 최근 {b.closed.length}건</p>{/if}
      </div>
    </div>

    <h3>상태 전이 타임라인</h3>
    <ol class="rows">
      {#each b.timeline as t, i (i)}
        <li class="tl">
          <span class="tm tnum">{kstStamp(t.at, now.minute)}</span>
          <span><Term domain="candidateState" code={t.state} />{#if t.terminal_reason} · <Term domain="terminal" code={t.terminal_reason} />{/if}</span>
          <span class="dim"><Term domain="strategy" code={t.strategy_id} /></span>
        </li>
      {:else}
        <li class="dim">{unread ? '러너 기록을 읽지 못함' : '러너가 찍은 전이 없음'}</li>
      {/each}
    </ol>

    <details class="fold">
      <summary>미진입 기록 {b.no_trades_total_count}건</summary>
      <ul class="rows">
        {#each foldNoTrades(b.no_trades) as f (f.row.candidate_id + (f.row.decided_at ?? '') + f.count)}
          {@const r = f.row}
          <li class="nt">
            <span class="tm tnum">{#if f.count > 1}{f.first_at ? kstStamp(f.first_at, now.minute) : '시각 없음'}–{f.last_at ? kstStamp(f.last_at, now.minute) : '시각 없음'}{:else}{r.decided_at ? kstStamp(r.decided_at, now.minute) : '시각 없음'}{/if}</span>
            <span>{r.reasons.map((x) => say('noTrade', x, x)).join(' · ')}{#if f.count > 1} <span class="dim">×{f.count}</span>{/if}</span>
            <span class="dim"><Term domain="dataQuality" code={r.data_quality} />{r.missing_condition ? ` · 빠진 조건 ${r.missing_condition}` : ''}</span>
          </li>
        {:else}
          <li class="dim">{unread ? '러너 기록을 읽지 못함' : '미진입 기록 없음'}</li>
        {/each}
      </ul>
      {#if b.no_trades_total_count > b.no_trades.length}<p class="dim">{b.no_trades_total_count}건 중 최근 {b.no_trades.length}건</p>{/if}
    </details>

    {#if b.row_defects.length || b.defects.length}
      <p class="dim">읽지 못한 러너 행 {b.row_defects.length + b.defects.length}건 — {[...b.row_defects.map((d) => `${d.table} ${d.key}: ${d.reason}`), ...b.defects.map((d) => d.reason)].join(' · ')}</p>
    {/if}
    {#if error}<ErrorState {error} {pending} {onretry} compact />{/if}
  {:else if error}
    <ErrorState {error} {pending} {onretry} />
    <ScenarioOnDemand {market} {symbol} />
  {:else}
    <SkLines lines={8} label="러너 사실" />
  {/if}
</div>

<style>
  .bot {
    display: grid;
    gap: var(--sp-16);
    min-width: 0;
  }

  .cols {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: var(--sp-16) var(--gutter);
  }

  .col {
    display: grid;
    align-content: start;
    gap: 8px;
    min-width: 0;
  }

  @media (max-width: 1100px) {
    .cols {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  h3 {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 10px;
    margin-top: 6px;
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
  }

  .rows {
    display: grid;
  }

  .rows li {
    border-top: 1px solid var(--line);
  }

  .rows button,
  .nt,
  .tl {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 12px;
    width: 100%;
    padding: 8px 0;
    text-align: left;
    font-size: var(--fs-14);
    color: var(--ink);
  }

  .rows button:hover .nm {
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .tm {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .dim {
    font-size: var(--fs-12);
    font-weight: 400;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .mline {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .lot {
    margin-left: 8px;
    min-height: 32px;
    font-size: var(--fs-13);
    color: var(--ink2);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .lot:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 1px;
  }

  .fold > summary {
    cursor: pointer;
    font-size: var(--fs-14);
    color: var(--ink2);
    padding: 6px 0;
  }
</style>
