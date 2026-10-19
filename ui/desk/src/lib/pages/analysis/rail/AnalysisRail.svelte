<script lang="ts">
  /**
   * 오른쪽 레일(2026-10-14 개편, D2 C안) — 첫 화면에서 차트 옆, 페이지와 함께 올라감(정민님 10-19 — 따라 내려오지 않게): 호가·체결 · 시나리오 · 관리
   * (정민님 10-19 변경 3: 한 사실은 한 곳 — 시나리오 = 가격 사다리 + 상태 한 줄, 관리 = 보유 로트의 관리 칸. 손절선 · 수량 · 손익 ·
   * 걸린 매도는 주문 상자의 보유 칸과 차트의 수량 이름표 선이 보이므로 레일에 다시 두지 않는다. 주문은 주문 상자 하나).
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
  import type { Level } from '../CandleChart.svelte';
  import ManagementLines from '../ManagementLines.svelte';
  import OrderBookPanel from '../OrderBookPanel.svelte';
  import { analysisPath } from '../../../nav';
  import { router } from '../../../router.svelte';
  import RailLadder from './RailLadder.svelte';

  let {
    market,
    symbol,
    live = null,
    bot,
    activeSlot = null,
    unfollowed = null,
    levels = [],
    price = null,
  }: {
    market: 'KR' | 'US';
    symbol: string;
    live?: LiveMessage | null;
    bot: BotEnvelope | null;
    /** 차트의 레벨에 마우스가 올라간 시나리오 칸(카드 강조). */
    activeSlot?: string | null;
    /** 보유 중인데 공시가 '자동 청산 없는 동결'로 분류됐으면 그 공시 한 줄(제목·접수일) — 없으면 null. */
    unfollowed?: { title: string; filed_on: string | null } | null;
    /** 차트에 그린 러너 · 보유 · 매도 자리 선(`levelsOf`) — 사다리. */
    levels?: readonly Level[];
    /** 지금 가격(수집기 실시간, 없으면 마지막 일봉 종가) — 사다리의 표지. */
    price?: string | null;
  } = $props();

  const b = $derived(bot?.data ?? null);
  const first = $derived(b?.scenario_cards[0] ?? null);
  const held = $derived((b?.positions ?? []).filter((p) => p.held !== false && Number(p.qty) > 0));
  const heldQty = $derived(held.reduce((n, p) => n + Number(p.qty), 0));
  const qty = new Intl.NumberFormat('ko-KR');

  function openPosition(e: Event, id: string) {
    overlays.open('drawer', { type: 'runtimePosition', id }, { returnFocus: e.currentTarget as HTMLElement });
  }
</script>

<div class="rail" aria-label="호가 · 시나리오 · 관리">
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
    <h2>시나리오{#if first} <span class="meta">· {first.slot}</span>{/if}</h2>
    {#if b}
      <RailLadder {levels} {price} />
      <!-- 상태 한 줄(정민님 10-19 변경 3) — 카드 전부 · 다음 조건 · 판정은 '봇 판단' 절 한 곳. -->
      {#if b.tracked === false}
        <p class="line" use:tip={b.tracked_blank_reason}>러너 유니버스 밖 — 분석용 계산만</p>
      {:else if b.runtime_source.status !== 'READY'}
        <p class="line" use:tip={b.runtime_source.blank_reason}>러너 {say('runtimeSource', b.runtime_source.status, b.runtime_source.status)}</p>
      {:else if first}
        <p class="line" class:active={activeSlot === first.slot}>
          <Term domain="candidateState" code={first.candidate.state} />{#if first.candidate.entry_state} · <Term domain="entryState" code={first.candidate.entry_state} />{/if}{#if b.scenario_cards_total_count > 1} <span class="dim">· 외 {b.scenario_cards_total_count - 1}</span>{/if}
          <a class="more" href={router.href(analysisPath(market, symbol, 'bot'))}>봇 판단 →</a>
        </p>
      {:else}
        <p class="line" use:tip={b.scenario_blank_reason}>러너 시나리오 없음 <a class="more" href={router.href(analysisPath(market, symbol, 'bot'))}>봇 판단 →</a></p>
      {/if}
    {:else}
      <p class="dim">러너 사실 받는 중</p>
    {/if}
  </div>

  <div class="blk">
    <h2>관리{#if held.length} <span class="meta tnum">· {qty.format(heldQty)}주</span>{/if}</h2>
    <!-- 손절선 · 수량 · 손익 · 걸린 매도는 주문 상자의 보유 칸과 차트의 수량 이름표 선 — 여기는 관리 칸만(변경 3: 한 사실은 한 곳). -->
    {#if held.length}
      {#each held as p (p.position_id)}
        <ManagementLines lot={p} label={held.length > 1 ? `계좌 ${p.account_id} · 로트 ${p.lot_id}` : null} />
        <button type="button" class="more lot" onclick={(e) => openPosition(e, p.position_id)}>로트 자세히 →</button>
      {/each}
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

  .meta {
    font-weight: 400;
    color: var(--ink3);
  }

  .line.active {
    color: var(--ink);
  }

  .line .more {
    margin-left: 8px;
  }

  .more {
    font-size: var(--fs-13);
    color: var(--ink2);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .lot {
    justify-self: start;
    min-height: 32px;
    text-align: left;
  }

  .lot:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 1px;
  }
</style>
