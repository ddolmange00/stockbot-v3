<script lang="ts">
  /**
   * 오른쪽 패널(정민님 10-19 확정 시안 — 스크롤 따라오지 않음): 셋업 → 호가(5단, 펼치면 10단) → 관리(보유 시).
   * 셋업 = 일봉 차트 겹침 `overlays.setups`(서버 순서 그대로) — 줄마다 이름 · 상태 · 형성 · E/X/H · 진입선까지 · 봇 칸(러너 연결).
   * 줄을 누르면 차트가 그 셋업 도형으로 바뀐다(`setupFocus`). 호가 = 수집기 값(`/ws/v1` live.quote), 관리 = `ui.runtime_instrument.v1` 보유 로트의 관리 칸.
   * 화면은 상태 · 판정 · 순위를 만들지 않는다 — 값과 말은 서버 · 용어집.
   */
  import type { Bar, BotEnvelope } from '../../../data/instrument';
  import type { LiveMessage } from '../../../data/live';
  import type { SetupItem, SetupOverlay } from '../../../data/setups';
  import { say } from '../../../glossary';
  import { tabPath } from '../../../nav';
  import { router } from '../../../router.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import ManagementLines from '../ManagementLines.svelte';
  import OrderBookPanel from '../OrderBookPanel.svelte';
  import { SETUP_STATE_SHORT, faded, itemKey, setupAge, setupBotCell, setupHeadLine, setupName } from '../setups';
  import { numberText } from '../view';

  let {
    market,
    live = null,
    bot,
    setups = null,
    bars = [],
    selected = null,
    onpick,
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
    /** 보유 중인데 공시가 '자동 청산 없는 동결'로 분류됐으면 그 공시 한 줄(제목·접수일) — 없으면 null. */
    unfollowed?: { title: string; filed_on: string | null } | null;
  } = $props();

  const b = $derived(bot?.data ?? null);
  const held = $derived((b?.positions ?? []).filter((p) => p.held !== false && Number(p.qty) > 0));
  const heldQty = $derived(held.reduce((n, p) => n + Number(p.qty), 0));
  const qty = new Intl.NumberFormat('ko-KR');
  const items = $derived(setups?.items ?? null);
  const head = $derived(setupHeadLine(setups, bars));
  const autoHref = $derived(router.href(tabPath('auto', market === 'KR' ? 'kr' : 'us')));

  /** 호가 단계(정민님 10-19 — 5단, 펼치면 10단). 서버가 준 단계보다 많이 펼치지 않는다. */
  let deep = $state(false);
  const levels = $derived(live?.quote?.levels.length ?? 0);
  const depth = $derived(deep ? 10 : 5);

  const lv = (v: number | null) => (v === null ? '—' : numberText(v));

  function openPosition(e: Event, id: string) {
    overlays.open('drawer', { type: 'runtimePosition', id }, { returnFocus: e.currentTarget as HTMLElement });
  }
</script>

<div class="rail" aria-label="셋업 · 호가 · 관리">
  {#if unfollowed && held.length}
    <div class="blk alert" role="status">
      <h2>보유 동결 · 자동 청산 없음</h2>
      <p>{unfollowed.title}{#if unfollowed.filed_on} · {unfollowed.filed_on}{/if}</p>
    </div>
  {/if}

  <section class="blk" aria-label="셋업">
    <div class="hd"><h2>셋업</h2>{#if items}<span class="meta tnum">{items.length}개</span>{/if}</div>
    {#if head}<p class="judged" use:tip={head.tip ?? (items === null ? (setups?.blank_reason ?? null) : null)}>{head.text}</p>{/if}
    {#if items === null}
      <!-- 판정 못 한 원인이 머리 줄에 있으면 서버 문장은 그 툴팁(같은 사실을 두 번 쓰지 않는다). -->
      {#if !setups?.last_unjudged}<p class="dim">{setups?.blank_reason ?? (setups === null ? '일봉 받는 중' : '셋업 계산 못 함')}</p>{/if}
    {:else if items.length === 0}
      <p class="dim">셋업 없음{setups?.lookback ? ` · 최근 ${setups.lookback}봉` : ''}</p>
    {:else}
      <ul class="list">
        {#each items as item (itemKey(item))}
          {@const on = itemKey(item) === selected}
          {@const live_ = !faded(item)}
          {@const cell = setupBotCell(item, setups?.runner_source ?? null)}
          <li>
            <button type="button" class="pick" class:on class:past={!live_} aria-pressed={on} onclick={() => onpick(item)}>
              <span class="r1">
                <span class="nm" use:tip={setupName(item)}>{say('setup', item.setup, item.setup)}</span>
                <span class="st" class:live={live_} use:tip={say('setupState', item.state, item.state)}>{SETUP_STATE_SHORT[item.state]} <span class="code">{item.state}</span></span>
                {#if setupAge(item)}<span class="age">{setupAge(item)}</span>{/if}
              </span>
              <span class="exh tnum">
                <span class="tg e">E</span><span>{lv(item.entry)}</span>
                <span class="tg x">X</span><span>{lv(item.invalidation)}</span>
                <span class="tg h">H</span><span>{lv(item.hard_stop)}</span>
              </span>
              {#if item.entry_dist_atr !== null}<span class="dist tnum">진입선까지 {numberText(item.entry_dist_atr)} ATR</span>{/if}
            </button>
            <p class="bot">
              <span class:on={cell.on} use:tip={cell.tip}>{cell.text}</span>
              <a href={autoHref}>자동매매</a>
            </p>
          </li>
        {/each}
      </ul>
    {/if}
  </section>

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

  .judged {
    margin: 2px 0 6px;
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

  .list li {
    padding: 4px 0 8px;
    border-top: 1px solid var(--line);
  }

  /* 셋업 줄 — 누르면 차트가 그 셋업 도형으로. 고른 줄 = 옅은 면(박스 아님). */
  .pick {
    display: block;
    width: calc(100% + 20px);
    margin: 0 -10px;
    padding: 6px 10px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--ink);
    font: inherit;
    text-align: left;
    cursor: pointer;
    transition: background-color var(--dur-hover) var(--ease);
  }

  .pick:hover {
    background: var(--s1);
  }

  .pick.on {
    background: var(--s2);
  }

  .pick.past {
    color: var(--ink2);
  }

  .pick:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 1px;
  }

  .r1 {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-width: 0;
  }

  .nm {
    font-size: var(--fs-14);
    font-weight: 600;
    overflow-wrap: anywhere;
  }

  .st {
    flex: none;
    font-size: var(--fs-12);
    font-weight: 600;
    color: var(--ink3);
  }

  .st.live {
    color: var(--pt);
  }

  .code {
    font-family: var(--f-mono);
    font-weight: 500;
  }

  .age {
    flex: none;
    margin-left: auto;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .exh {
    display: grid;
    grid-template-columns: auto 1fr auto 1fr auto 1fr;
    gap: 2px 6px;
    margin-top: 4px;
    font-family: var(--f-mono);
    font-size: var(--fs-13);
  }

  .tg.e {
    color: var(--pt);
  }

  .tg.x {
    color: var(--ink2);
  }

  .tg.h {
    color: var(--warn);
  }

  .dist {
    display: block;
    margin-top: 2px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .bot {
    display: flex;
    align-items: baseline;
    gap: 6px;
    padding: 0 10px 0 0;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .bot .on {
    font-weight: 600;
    color: var(--pt);
  }

  .bot a {
    flex: none;
    margin-left: auto;
    color: var(--ink3);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .bot a:hover {
    color: var(--ink);
  }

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
  .deep:focus-visible,
  .bot a:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 1px;
  }

  @media (prefers-reduced-motion: reduce) {
    .pick {
      transition: none;
    }
  }
</style>
