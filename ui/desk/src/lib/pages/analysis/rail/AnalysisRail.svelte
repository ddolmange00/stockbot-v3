<script lang="ts">
  /**
   * 오른쪽 패널(정민님 10-19 확정 시안 — 스크롤 따라오지 않음): 호가(5단, 펼치면 10단 — 차트와 같은 높이에서 함께 보이게, 정민님 10-19) →
   * 셋업 → 관리(보유 시). 좁은 화면(본문 아래로 쌓일 때)도 같은 순서.
   * 셋업 = 일봉 차트 겹침 `overlays.setups`(서버 순서 그대로) — 줄마다 이름 · 상태 · 형성 · E/X/H · 진입선까지 · 봇 칸(러너 연결).
   * 줄을 누르면 차트가 그 셋업 도형으로 바뀐다(`setupFocus`). 호가 = 수집기 값(`/ws/v1` live.quote), 관리 = `ui.runtime_instrument.v1` 보유 로트의 관리 칸.
   * 화면은 상태 · 판정 · 순위를 만들지 않는다 — 값과 말은 서버 · 용어집.
   */
  import type { Bar, BotEnvelope } from '../../../data/instrument';
  import type { LiveMessage } from '../../../data/live';
  import type { SetupItem, SetupOverlay } from '../../../data/setups';
  import { overlays } from '../../../shell/overlay.svelte';
  import ManagementLines from '../ManagementLines.svelte';
  import OrderBookPanel from '../OrderBookPanel.svelte';
  import SetupList from './SetupList.svelte';
  import { contractGaps } from '../../../shell/gaps.svelte';
  import { untrack } from 'svelte';

  let {
    market,
    live = null,
    bot,
    setups = null,
    bars = [],
    selected = null,
    onpick,
    loaded = false,
    unfollowed = null,
  }: {
    market: 'KR' | 'US';
    live?: LiveMessage | null;
    bot: BotEnvelope | null;
    /** 일봉 차트 겹침의 셋업 블록 — 일봉을 아직 못 받았거나 옛 서버면 null. */
    setups?: SetupOverlay | null;
    /** 그 일봉(뺀 봉의 날짜를 읽는다). */
    bars?: readonly Bar[];
    /** 차트에 그리는 셋업(`itemKey`). */
    selected?: string | null;
    onpick: (item: SetupItem) => void;
    /** 일봉을 받았는가(셋업 블록이 없을 때 받는 중인지 · 서버가 싣지 않는지 가른다). */
    loaded?: boolean;
    /** 보유 중인데 공시가 '자동 청산 없는 동결'로 분류됐으면 그 공시 한 줄(제목·접수일) — 없으면 null. */
    unfollowed?: { title: string; filed_on: string | null } | null;
  } = $props();

  const b = $derived(bot?.data ?? null);
  const held = $derived((b?.positions ?? []).filter((p) => p.held !== false && Number(p.qty) > 0));
  const heldQty = $derived(held.reduce((n, p) => n + Number(p.qty), 0));
  const qty = new Intl.NumberFormat('ko-KR');
  // 시안에 있고 계약에 없는 칸(정민님 10-19 시안) — 화면에 지어내지 않고 계약 공백 목록에.
  $effect(() => {
    if (!setups?.items?.some((i) => i.runner)) return;
    untrack(() => contractGaps.register('셋업 줄 봇 행동 문장(예: E 닿으면 매수)', 'overlays.setups[].runner 에 행동 문장 필드 없음 — 진입 · 후보 상태 용어만'));
  });
  $effect(() => {
    if (!b || held.length) return;
    untrack(() => contractGaps.register('관리 칸 계좌 조회 줄(Shadow · 모의 · 실계좌 조회 시각)', 'ui.runtime_instrument.v1 에 계좌별 조회 시각 없음'));
  });

  /** 호가 단계(정민님 10-19 — 5단, 펼치면 10단). 서버가 준 단계보다 많이 펼치지 않는다. */
  let deep = $state(false);
  const levels = $derived(live?.quote?.levels.length ?? 0);
  const depth = $derived(deep ? 10 : 5);

  function openPosition(e: Event, id: string) {
    overlays.open('drawer', { type: 'runtimePosition', id }, { returnFocus: e.currentTarget as HTMLElement });
  }
</script>

<div class="rail" aria-label="호가 · 셋업 · 관리">
  {#if unfollowed && held.length}
    <div class="blk alert" role="status">
      <h2>보유 동결 · 자동 청산 없음</h2>
      <p>{unfollowed.title}{#if unfollowed.filed_on} · {unfollowed.filed_on}{/if}</p>
    </div>
  {/if}

  <section class="blk" aria-label="호가">
    <div class="hd rule">
      <h2>호가</h2>
      {#if levels > 1}<span class="meta tnum">{Math.min(depth, levels)}단</span>{/if}
      {#if levels > 5}
        <button type="button" class="deep" aria-expanded={deep} onclick={() => (deep = !deep)}>{deep ? '5단으로' : '10단 펼치기'}</button>
      {/if}
    </div>
    <OrderBookPanel {live} {market} {depth} />
  </section>

  <SetupList {market} {setups} {bars} {selected} {onpick} {loaded} />

  <section class="blk" aria-label="관리">
    <div class="hd rule"><h2>관리</h2>{#if held.length}<span class="meta tnum">{qty.format(heldQty)}주</span>{/if}</div>
    {#if held.length}
      {#each held as p (p.position_id)}
        <ManagementLines lot={p} label={held.length > 1 ? `계좌 ${p.account_id} · 로트 ${p.lot_id}` : null} />
        <button type="button" class="more" onclick={(e) => openPosition(e, p.position_id)}>로트 자세히</button>
      {/each}
    {:else if b}
      <p class="none">보유 없음{b.closed_positions ? ` · 지난 보유 ${b.closed_positions}건` : ''}</p>
    {:else}
      <p class="dim">러너 사실 받는 중</p>
    {/if}
  </section>
</div>

<style>
  .rail {
    display: grid;
    gap: 20px;
    min-width: 0;
  }

  .blk {
    display: grid;
    gap: 0;
    min-width: 0;
  }

  .hd {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }

  .hd.rule {
    padding-bottom: 6px;
    border-bottom: 1px solid var(--line);
  }

  h2 {
    font-size: var(--fs-15);
    font-weight: 700;
    color: var(--ink);
  }

  .meta {
    font-family: var(--f-mono);
    font-size: var(--fs-12);
    color: var(--ink3);
  }


  .alert h2 {
    color: var(--crit);
  }

  .alert p {
    font-size: var(--fs-13);
    color: var(--ink);
    overflow-wrap: anywhere;
  }


  /* 셋업 줄 — 누르면 차트가 그 셋업 도형으로. 고른 줄 = 옅은 면(박스 아님). */




















  .deep {
    margin-left: auto;
    border: 0;
    background: none;
    font: inherit;
    font-size: var(--fs-12);
    color: var(--ink2);
    cursor: pointer;
  }

  .deep:hover {
    color: var(--ink);
  }

  .none {
    padding-top: 6px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .dim {
    padding-top: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .more {
    justify-self: start;
    min-height: 32px;
    border: 0;
    background: none;
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink2);
    text-decoration: underline;
    text-underline-offset: 3px;
    cursor: pointer;
  }

  .more:focus-visible,
  .deep:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 1px;
  }

</style>
