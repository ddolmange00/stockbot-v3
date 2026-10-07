<script lang="ts">
  /**
   * 시나리오 탭(§5.4) — 이 종목의 러너 후보·시나리오 전부: 카드(열린 시나리오) · 열린 후보(시나리오 전) · 최근 종결 · 미진입 기록 ·
   * 상태 전이 타임라인(러너가 찍은 시각만). 평가 요청 상태·개정 이력처럼 러너가 보관하지 않는 칸은 서버 공백 줄로.
   * 행을 누르면 P-02(후보) — 러너 원천 드로어.
   */
  import type { BotEnvelope } from '../../data/instrument';
  import type { FetchError } from '../../data/protocol';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import Term from '../../widgets/Term.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Section from '../auto/Section.svelte';
  import ScenarioCard from './ScenarioCard.svelte';
  import ScenarioOnDemand from './ScenarioOnDemand.svelte';

  let {
    market,
    symbol,
    bot,
    error,
    pending,
    onretry,
  }: { market: 'KR' | 'US'; symbol: string; bot: BotEnvelope | null; error: FetchError | null; pending: boolean; onretry: () => void } = $props();

  const b = $derived(bot?.data ?? null);
  /** 러너 원천을 못 읽었으면 아래 목록의 '없음'은 사실이 아니다 — 모름으로 쓴다. */
  const unread = $derived(b?.runtime_source.status === 'NOT_READY');
  const withoutCard = $derived(b ? b.open.filter((c) => !b.scenario_cards.some((card) => card.candidate.candidate_id === c.candidate_id)) : []);

  function openCandidate(id: string, e: Event) {
    overlays.open('drawer', { type: 'runtimeCandidate', id }, { returnFocus: e.currentTarget as HTMLElement });
  }
</script>

{#if b}
  <div class="cols">
    <Section id="sc-cards" eyebrow="S1" title="열린 시나리오" meta={{ tone: b.runtime_source.status === 'READY' ? 'ok' : 'warn', text: b.runtime_source.blank_reason ?? `러너 ${say('runtimeSource', b.runtime_source.status, b.runtime_source.status)}` }}>
      {#each b.scenario_cards as card (card.slot)}
        <ScenarioCard {card} gaps={b.gaps} />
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
    </Section>

    <Section id="sc-open" eyebrow="S2" title="열린 후보 · 최근 종결">
      <ul class="rows">
        {#each [...withoutCard, ...b.closed] as c (c.candidate_id)}
          <li>
            <button type="button" onclick={(e) => openCandidate(c.candidate_id, e)}>
              <span class="st"><Term domain="candidateState" code={c.state} />{#if c.entry_state} · <Term domain="entryState" code={c.entry_state} />{/if}{#if c.terminal_reason} · <Term domain="terminal" code={c.terminal_reason} />{/if}</span>
              <span class="nm">{c.strategy_id} <span class="mono">{c.structural_scope}</span> · <Term domain="horizon" code={c.horizon} /></span>
              <span class="tm tnum">{c.ended_at ? `종결 ${kstStamp(c.ended_at, now.minute)}` : c.created_at ? `발견 ${kstStamp(c.created_at, now.minute)}` : ''}</span>
            </button>
          </li>
        {:else}
          <li class="dim">{unread ? '알 수 없음 — 러너 기록을 읽지 못함' : '시나리오 없는 열린 후보·최근 종결 없음'}</li>
        {/each}
      </ul>
      {#if b.closed_total_count > b.closed.length}<p class="dim">종결 {b.closed_total_count}건 중 최근 {b.closed.length}건</p>{/if}
    </Section>

    <Section id="sc-nt" eyebrow="S3" title="미진입 기록">
      <ul class="rows">
        {#each b.no_trades as r (r.candidate_id + (r.decided_at ?? ''))}
          <li class="nt">
            <span class="tm tnum">{r.decided_at ? kstStamp(r.decided_at, now.minute) : '시각 없음'}</span>
            <span>{r.reasons.map((x) => say('noTrade', x, x)).join(' · ')}</span>
            <span class="dim"><Term domain="dataQuality" code={r.data_quality} />{r.missing_condition ? ` · 빠진 조건 ${r.missing_condition}` : ''}</span>
          </li>
        {:else}
          <li class="dim">{unread ? '알 수 없음 — 러너 기록을 읽지 못함' : '미진입 기록 없음'}</li>
        {/each}
      </ul>
      {#if b.no_trades_total_count > b.no_trades.length}<p class="dim">{b.no_trades_total_count}건 중 최근 {b.no_trades.length}건</p>{/if}
    </Section>

    <Section id="sc-tl" eyebrow="S4" title="상태 전이 타임라인">
      <ol class="rows">
        {#each b.timeline as t, i (i)}
          <li class="tl">
            <span class="tm tnum">{kstStamp(t.at, now.minute)}</span>
            {#if t.kind === 'CANDIDATE'}
              <span><Term domain="candidateState" code={t.state} />{#if t.terminal_reason} · <Term domain="terminal" code={t.terminal_reason} />{/if}</span>
              <span class="dim mono">{t.strategy_id}</span>
            {:else}
              <span>미진입 — {(t.reasons ?? []).map((x) => say('noTrade', x, x)).join(' · ')}</span>
            {/if}
          </li>
        {:else}
          <li class="dim">{unread ? '알 수 없음 — 러너 기록을 읽지 못함' : '러너가 찍은 전이 없음'}</li>
        {/each}
      </ol>
    </Section>
  </div>
  {#if b.row_defects.length || b.defects.length}
    <p class="dim">읽지 못한 러너 행 {b.row_defects.length + b.defects.length}건 — {[...b.row_defects.map((d) => `${d.table} ${d.key}: ${d.reason}`), ...b.defects.map((d) => d.reason)].join(' · ')}</p>
  {/if}
  {#if error}<ErrorState {error} {pending} {onretry} compact />{/if}
{:else if error}
  <ErrorState {error} {pending} {onretry} />
  <ScenarioOnDemand {market} {symbol} />
{:else}
  <SkLines lines={8} />
{/if}

<style>
  .cols {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: var(--sp-24) var(--gutter);
  }

  @media (max-width: 1100px) {
    .cols {
      grid-template-columns: minmax(0, 1fr);
    }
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
    color: var(--ink3);
    overflow-wrap: anywhere;
  }
</style>
