<script lang="ts">
  /**
   * 오른쪽 레일(2026-10-14 개편, D2 C안) — 첫 화면에서 차트 옆, 아래로 내려 읽는 동안에도 고정: 호가·체결 · 봇 · 내 포지션.
   * 장중에 실적·공시를 읽으면서 호가와 봇 상태를 계속 본다(토스증권의 차트|호가 이웃 배치를 문서형 화면에 옮긴 것).
   * 값은 서버 그대로: 호가 = 수집기 값(`/ws/v1` live.quote) + 서버 세션 판정, 봇 = `ui.runtime_instrument.v1`(러너 카드·보유),
   * 봇 칸은 한 줄씩(시나리오 칸 · 후보 상태 · 진입 상태) — 카드 전부와 [시나리오 보기](분석용 요청)는 '봇 판단' 절(정본 한 곳).
   * 화면은 판정·점수를 만들지 않는다.
   * 보유가 공시 분류 '자동 청산 없는 동결'(corporate_action_unfollowed — 8f 공시 커널)에 걸리면 레일 맨 위에 그 사실과 원인을 보인다.
   */
  import type { BotEnvelope } from '../../../data/instrument';
  import type { LiveMessage } from '../../../data/live';
  import { say } from '../../../glossary';
  import { overlays } from '../../../shell/overlay.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import Term from '../../../widgets/Term.svelte';
  import OrderBookPanel from '../OrderBookPanel.svelte';
  import { analysisPath } from '../../../nav';
  import { router } from '../../../router.svelte';
  import { priceText } from '../view';

  let {
    market,
    symbol,
    live = null,
    bot,
    activeSlot = null,
    unfollowed = null,
  }: {
    market: 'KR' | 'US';
    symbol: string;
    live?: LiveMessage | null;
    bot: BotEnvelope | null;
    /** 차트의 레벨에 마우스가 올라간 시나리오 칸(카드 강조). */
    activeSlot?: string | null;
    /** 보유 중인데 공시가 '자동 청산 없는 동결'로 분류됐으면 그 공시 한 줄(제목·접수일) — 없으면 null. */
    unfollowed?: { title: string; filed_on: string | null } | null;
  } = $props();

  const b = $derived(bot?.data ?? null);
  const cards = $derived(b?.scenario_cards ?? []);
  const held = $derived((b?.positions ?? []).filter((p) => p.held !== false && Number(p.qty) > 0));
  const qty = new Intl.NumberFormat('ko-KR');

  function openPosition(e: Event, id: string) {
    overlays.open('drawer', { type: 'runtimePosition', id }, { returnFocus: e.currentTarget as HTMLElement });
  }
</script>

<div class="rail" aria-label="호가 · 봇 · 내 포지션">
  {#if unfollowed && held.length}
    <div class="blk alert" role="status">
      <h2>보유 종목 동결 — 자동 청산 없음</h2>
      <p>{unfollowed.title}{#if unfollowed.filed_on} · {unfollowed.filed_on}{/if}</p>
      <p class="dim">신규 매수·불타기는 막히고 보유는 그대로 둡니다. 직접 판단이 필요합니다.</p>
    </div>
  {/if}

  <div class="blk">
    <h2>호가 · 체결</h2>
    <OrderBookPanel {live} {market} />
  </div>

  <div class="blk">
    <h2>봇</h2>
    {#if b}
      {#if b.tracked === false}
        <p class="line" use:tip={b.tracked_blank_reason}>러너 유니버스 밖 — 분석용 계산만</p>
      {:else if b.runtime_source.status !== 'READY'}
        <p class="line" use:tip={b.runtime_source.blank_reason}>러너 {say('runtimeSource', b.runtime_source.status, b.runtime_source.status)}</p>
      {/if}
      {#if cards.length}
        <ul class="sc">
          {#each cards as card (card.slot)}
            <li class:active={activeSlot === card.slot}>
              <b>{card.slot}</b> · <Term domain="candidateState" code={card.candidate.state} />{#if card.candidate.entry_state} · <Term domain="entryState" code={card.candidate.entry_state} />{/if}
            </li>
          {/each}
        </ul>
        {#if b.scenario_cards_total_count > cards.length}<p class="dim">러너 시나리오 {b.scenario_cards_total_count}건 중 {cards.length}건</p>{/if}
      {:else}
        <p class="line" use:tip={b.scenario_blank_reason}>러너 시나리오 없음</p>
      {/if}
      <a class="more" href={router.href(analysisPath(market, symbol, 'bot'))}>봇 판단 — 계획 · 시나리오 · 기록 →</a>
    {:else}
      <p class="dim">러너 사실 받는 중</p>
    {/if}
  </div>

  <div class="blk">
    <h2>내 포지션</h2>
    {#if held.length}
      <ul class="pos">
        {#each held as p (p.position_id)}
          <li>
            <button type="button" class="open" onclick={(e) => openPosition(e, p.position_id)}>
              <span class="tnum"><b>{qty.format(Number(p.qty))}주</b> · 평단 {priceText(p.avg_price)}</span>
              <span class="tnum dim">손절 {p.stop ? priceText(p.stop) : '—'}{#if p.mark} · 현재 {priceText(p.mark)}{/if} · <Term domain="positionPhase" code={p.phase} /></span>
            </button>
          </li>
        {/each}
      </ul>
    {:else if b}
      <p class="dim">보유 없음{b.closed_positions ? ` · 지난 보유 ${b.closed_positions}건` : ''}</p>
    {/if}
  </div>
</div>

<style>
  .rail {
    display: grid;
    gap: 0;
    min-width: 0;
  }

  .blk {
    display: grid;
    gap: 8px;
    padding: 12px 0 14px;
    border-top: 1px solid var(--line);
    min-width: 0;
  }

  .blk:first-child {
    border-top: 0;
    padding-top: 0;
  }

  h2 {
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
  }

  .alert h2 {
    color: var(--crit);
  }

  .alert p {
    font-size: var(--fs-13);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .line {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .pos {
    display: grid;
  }

  .sc {
    display: grid;
    gap: 2px;
  }

  .sc li {
    font-size: var(--fs-13);
    color: var(--ink2);
    padding: 2px 4px;
    border-radius: var(--r-chip);
    transition: background var(--dur-hover) var(--ease);
  }

  .sc li.active {
    background: var(--s2);
    color: var(--ink);
  }

  .sc b {
    color: var(--ink);
    font-weight: 600;
  }

  .more {
    font-size: var(--fs-13);
    color: var(--ink2);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .open {
    display: grid;
    gap: 2px;
    width: 100%;
    padding: 6px 4px;
    text-align: left;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
    color: var(--ink);
    transition: background var(--dur-hover) var(--ease);
  }

  .open:hover {
    background: var(--s1);
  }

  .open:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 1px;
  }
</style>
