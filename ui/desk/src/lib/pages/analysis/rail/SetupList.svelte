<script lang="ts">
  /**
   * 셋업 목록(정민님 10-19 확정 시안) — 종목분석 오른쪽 패널과 차트 작업면이 같이 쓴다. 일봉 차트 겹침 `overlays.setups`(서버 순서 그대로):
   * 머리 줄(판정한 날 · 뺀 봉) · 줄마다 이름 · 상태 · 형성 · 진입/무효/손절 · 진입선까지 · 봇 칸(러너 연결) · 자동매매.
   * 줄을 누르면 차트가 그 셋업 도형으로 바뀐다(부모 `onpick` → `setupFocus`). 화면은 상태 · 판정 · 순위를 만들지 않는다.
   * 2026-10-25: 끝난 셋업(무효 · 만료 — `faded`)은 아래 [지난 셋업 n] 묶음으로 접는다(차트 아이콘 줄 · 폰 시트와 같은 나눔, 기본 접힘 —
   * 지난 셋업을 차트에서 골라 두었으면 펼친 채로).
   */
  import type { Bar } from '../../../data/instrument';
  import type { SetupItem, SetupOverlay } from '../../../data/setups';
  import { say } from '../../../glossary';
  import { candidatesPath } from '../../../nav';
  import { router } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import { LEVEL_WORD, endedNote, faded, itemKey, setupAge, setupBotCell, setupHeadLine, setupName, stateShort, stateTip } from '../setups';
  import { numberText } from '../view';

  let {
    market,
    setups = null,
    bars = [],
    selected = null,
    onpick,
    loaded = false,
  }: {
    market: 'KR' | 'US';
    /** 일봉 차트 겹침의 셋업 블록 — 일봉을 아직 못 받았거나 옛 서버면 null. */
    setups?: SetupOverlay | null;
    /** 그 일봉(뺀 봉의 날짜를 읽는다). */
    bars?: readonly Bar[];
    /** 차트에 그리는 셋업(`itemKey`). */
    selected?: string | null;
    onpick: (item: SetupItem) => void;
    /** 일봉을 받았는가 — 받았는데 `setups` 가 null 이면 이 서버가 셋업 겹침을 싣지 않는 것(받는 중이 아님). */
    loaded?: boolean;
  } = $props();

  const items = $derived(setups?.items ?? null);
  const head = $derived(setupHeadLine(setups, bars));
  const autoHref = $derived(router.href(candidatesPath(market)));
  const lv = (v: number | null) => (v === null ? '—' : numberText(v));
  const live = $derived(items?.filter((it) => !faded(it)) ?? []);
  const past = $derived(items?.filter((it) => faded(it)) ?? []);
  /** null = 사용자가 아직 안 건드림(지난 셋업을 골라 두었을 때만 펼침) · 그 뒤로는 사용자 선택. */
  let pastOpen = $state<boolean | null>(null);
  const pastShown = $derived(pastOpen ?? past.some((it) => itemKey(it) === selected));
</script>

{#snippet row(item: SetupItem)}
  {@const on = itemKey(item) === selected}
  {@const live_ = !faded(item)}
  {@const cell = setupBotCell(item, setups?.runner_source ?? null)}
  <li>
    <button type="button" class="pick" class:on class:past={!live_} aria-pressed={on} onclick={() => onpick(item)}>
      <span class="r1">
        <span class="nm" use:tip={setupName(item)}>{say('setup', item.setup, item.setup)}</span>
        <span class="st" class:live={live_} use:tip={stateTip(item)}>{stateShort(item)}</span>
        {#if !live_ && endedNote(item)}<span class="age">{endedNote(item)}</span>{:else if setupAge(item)}<span class="age">{setupAge(item)}</span>{/if}
      </span>
      <span class="exh tnum">
        <span class="tg e">{LEVEL_WORD.E}</span><span>{lv(item.entry)}</span>
        <span class="tg x">{LEVEL_WORD.X}</span><span>{lv(item.invalidation)}</span>
        <span class="tg h">{LEVEL_WORD.H}</span><span>{lv(item.hard_stop)}</span>
      </span>
      {#if item.entry_dist_atr !== null}<span class="dist tnum">진입선까지 {numberText(item.entry_dist_atr)} ATR</span>{/if}
    </button>
    <p class="bot">
      <span class:on={cell.on} use:tip={cell.tip}>{cell.text}</span>
      <a href={autoHref}>자동매매</a>
    </p>
  </li>
{/snippet}

  <section class="blk" aria-label="셋업">
    <div class="hd"><h2>셋업</h2>{#if items}<span class="meta tnum">{live.length}개{past.length ? ` · 지난 ${past.length}` : ''}</span>{/if}</div>
    {#if head}<p class="judged" use:tip={head.tip ?? (items === null ? (setups?.blank_reason ?? null) : null)}>{head.text}</p>{/if}
    {#if items === null}
      <!-- 판정 못 한 원인이 머리 줄에 있으면 서버 문장은 그 툴팁(같은 사실을 두 번 쓰지 않는다). -->
      {#if !setups?.last_unjudged}<p class="dim">{setups?.blank_reason ?? (setups === null ? (loaded ? '이 서버는 셋업 정보를 보내지 않음' : '일봉 받는 중') : '셋업 계산 못 함')}</p>{/if}
    {:else if items.length === 0}
      <p class="dim">셋업 없음{setups?.lookback ? ` · 최근 ${setups.lookback}봉` : ''}</p>
    {:else}
      {#if live.length > 0}
        <ul class="list">
          {#each live as item (itemKey(item))}{@render row(item)}{/each}
        </ul>
      {:else}
        <p class="dim">살아 있는 셋업 없음</p>
      {/if}
      {#if past.length > 0}
        <button type="button" class="pastt" aria-expanded={pastShown} onclick={() => (pastOpen = !pastShown)}>
          <span class="chev" aria-hidden="true">{pastShown ? '▾' : '▸'}</span> 지난 셋업 <span class="tnum">{past.length}</span>
          <span class="pnote">무효 · 만료</span>
        </button>
        {#if pastShown}
          <ul class="list">
            {#each past as item (itemKey(item))}{@render row(item)}{/each}
          </ul>
        {/if}
      {/if}
    {/if}
  </section>


<style>
  .blk {
    display: grid;
    min-width: 0;
  }

  .hd {
    display: flex;
    align-items: baseline;
    gap: 8px;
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

  .dim {
    padding-top: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .judged {
    margin: 2px 0 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .list li {
    padding: 4px 0 8px;
    border-top: 1px solid var(--line);
  }

  .pastt {
    display: flex;
    align-items: baseline;
    gap: 6px;
    min-height: 40px;
    margin-top: 4px;
    padding: 8px 0;
    border-top: 1px solid var(--line);
    background: none;
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink2);
    text-align: left;
    cursor: pointer;
  }

  .pastt:hover {
    color: var(--ink);
  }

  .pastt:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 1px;
  }

  .chev {
    width: 10px;
    color: var(--ink3);
  }

  .pnote {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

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

  /* 진입 · 무효 · 손절 이름(한글은 고정폭 글꼴 대신 본문 글꼴). */
  .tg {
    font-family: var(--f-sans);
    font-size: var(--fs-12);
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
