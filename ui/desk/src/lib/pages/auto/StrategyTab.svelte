<script lang="ts">
  /**
   * 자동매매 › 전략(DESK-1101 §5-7, 정민님 11-01 시안 B "목록 + 규칙 요약"): PC = 왼쪽 전략 목록(지금 판 — 이름 · 판 · 상태 · 진입 방식 ·
   * 보유 로트 · 평가손익, 그 아래 옛 판) · 오른쪽 고른 전략의 규칙 요약과 이 전략 보유. 폰 = 같은 목록 → 아래 시트 상세.
   * 원천 = `ui.strategies.v1`(요청 때 읽음, 30초 박자) — 이름 · 상태 · 규칙 문장은 서버가 패키지 정의에서 만든 말, 로트 · 평가손익은
   * 포트폴리오 답과 같은 값. 화면은 고르고 보일 뿐 문장 · 숫자를 만들지 않는다.
   */
  import { untrack } from 'svelte';
  import { requestRuntime } from '../../data/client.svelte';
  import type { FetchError } from '../../data/protocol';
  import type { RuntimeMarket } from '../../data/runtime';
  import type { StrategiesData, Strategy } from '../../data/strategies';
  import { now } from '../../now.svelte';
  import Sheet from '../../shell/Sheet.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import PhoneHead from '../../widgets/PhoneHead.svelte';
  import PhoneMore from '../../widgets/PhoneMore.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import StrategyDetail from './StrategyDetail.svelte';
  import { lotsText, metaLine, nameOf, outsideText, pickStrategy, pnlCell } from './strategy';
  import { MARKET_WORD } from './view';

  let { market }: { market: RuntimeMarket } = $props();

  let data = $state.raw<StrategiesData | null>(null);
  let error = $state<FetchError | null>(null);
  let seq = 0;

  function load() {
    const mine = ++seq;
    const m = market;
    void requestRuntime({ kind: 'strategies', market: m }).then((outcome) => {
      if (mine !== seq) return;
      if (outcome.kind === 'error') {
        error = outcome.error;
        return;
      }
      error = null;
      if (outcome.env.schema === 'ui.strategies.v1' && outcome.env.data.market === m) data = outcome.env.data;
    });
  }

  // 처음 · 시장을 바꿀 때 · 30초마다(보유 평가손익은 기준가를 따라 움직인다 — 포트폴리오와 같은 박자).
  const beat = $derived(Math.floor(now.ms / 30_000));
  $effect(() => {
    void beat;
    void market;
    untrack(load);
  });

  let selected = $state<string | null>(null);
  let sheetOpen = $state(false);
  /** 폰 첫 화면은 지금 판 앞 몇 줄만(한 구획 = 한 화면), 옛 판은 접어 둔다. */
  const PHONE_FIRST = 8;
  let phoneAll = $state(false);
  let heldOpen = $state(false);
  /** 옛 판 중 로트도 체결 전 주문도 없는 판은 접어 둔다 — 위험이 실린 판만 먼저(리드 11-01, 정민님 위임). */
  let idleOpen = $state(false);
  const heldLive = $derived(data ? data.held.filter((s) => s.lots > 0 || s.waiting > 0) : []);
  const heldIdle = $derived(data ? data.held.filter((s) => s.lots === 0 && s.waiting === 0) : []);
  const all = $derived(data ? [...data.strategies, ...data.held] : []);
  const current = $derived(pickStrategy(all, selected, !viewport.narrow));

  function open(s: Strategy) {
    selected = s.key;
    if (viewport.narrow) sheetOpen = true;
  }

  const newCount = $derived(data ? data.strategies.filter((s) => s.status === 'NEW_ENTRY').length : 0);
  const manageCount = $derived(data ? data.strategies.length - newCount + data.held.length : 0);
  const outsideLine = $derived(data ? outsideText(data.outside) : null);
</script>

{#snippet row(s: Strategy)}
  {@const nm = nameOf(s)}
  {@const pnl = pnlCell(s)}
  <li>
    <button type="button" class="row" class:sel={current?.key === s.key} aria-pressed={current?.key === s.key} onclick={() => open(s)}>
      <span class="n">
        <span class="name" class:unknown={!nm.known} use:tip={nm.tip}>{nm.text}</span>
        <small>{metaLine(s)}</small>
      </span>
      <span class="lots tnum">{lotsText(s)}</span>
      <span class="pnl tnum" class:up={pnl.tone === 'up'} class:down={pnl.tone === 'down'} use:tip={pnl.tip}>{pnl.text}</span>
    </button>
  </li>
{/snippet}

{#snippet phoneRow(s: Strategy)}
  {@const nm = nameOf(s)}
  {@const pnl = pnlCell(s)}
  <li>
    <PhoneRow
      title={nm.text}
      line={metaLine(s)}
      value={pnl.text}
      valueTone={pnl.tone}
      note={lotsText(s)}
      label="{nm.text} {s.version} 자세히"
      onopen={() => open(s)}
    />
  </li>
{/snippet}

<section class="strat" aria-label="전략">
  {#if error && !data}
    <ErrorState {error} onretry={load} />
  {:else if !data}
    <SkLines lines={8} />
  {:else}
    {@const d = data}
    {#if error}<p class="stale" use:tip={error.message}>갱신 실패 · 직전 값</p>{/if}
    {#if d.set_blank_reason}
      <p class="blank">배포된 전략 패키지 없음 — {d.set_blank_reason}</p>
    {:else if viewport.narrow}
      <PhoneHead title="신규 진입 {newCount} · 관리만 {manageCount}" aside={MARKET_WORD[market]} />
      {#if d.lots_blank_reason}<p class="note">{d.lots_blank_reason}</p>{/if}
      {#if outsideLine}<p class="note">{outsideLine}</p>{/if}
      <ul class="plist" aria-label="지금 판 전략 {d.strategies.length}개">
        {#each phoneAll ? d.strategies : d.strategies.slice(0, PHONE_FIRST) as s (s.key)}{@render phoneRow(s)}{/each}
      </ul>
      {#if d.strategies.length > PHONE_FIRST}
        <PhoneMore text={phoneAll ? '앞 전략만 보기' : `${d.strategies.length - PHONE_FIRST}개 더 보기`} onclick={() => (phoneAll = !phoneAll)} />
      {/if}
      {#if d.held.length > 0}
        <PhoneHead title="옛 판 {d.held.length}" aside="그 판으로 산 로트만 관리" level="group" />
        {#if heldOpen}
          <ul class="plist" aria-label="옛 판 {d.held.length}개">
            {#each [...heldLive, ...heldIdle] as s (s.key)}{@render phoneRow(s)}{/each}
          </ul>
        {/if}
        <PhoneMore text={heldOpen ? '옛 판 접기' : `옛 판 ${d.held.length}개 보기`} onclick={() => (heldOpen = !heldOpen)} />
      {/if}
    {:else}
      <div class="split">
        <div class="list">
          <h3 class="hd">전략 <small>신규 진입 {newCount} · 관리만 {manageCount} · {MARKET_WORD[market]} 보유</small></h3>
          {#if d.lots_blank_reason}<p class="note">{d.lots_blank_reason}</p>{/if}
          {#if outsideLine}<p class="note">{outsideLine}</p>{/if}
          <ul class="rows" aria-label="지금 판 전략 {d.strategies.length}개">
            {#each d.strategies as s (s.key)}{@render row(s)}{/each}
          </ul>
          {#if d.held.length > 0}
            <h3 class="hd old">옛 판 <small>새 진입 없음 — 그 판으로 산 로트만 관리</small></h3>
            {#if heldLive.length > 0}
              <ul class="rows" aria-label="로트가 있는 옛 판 {heldLive.length}개">
                {#each heldLive as s (s.key)}{@render row(s)}{/each}
              </ul>
            {/if}
            {#if heldIdle.length > 0}
              {#if idleOpen}
                <ul class="rows" aria-label="로트 없는 옛 판 {heldIdle.length}개">
                  {#each heldIdle as s (s.key)}{@render row(s)}{/each}
                </ul>
              {/if}
              <button type="button" class="more" aria-expanded={idleOpen} onclick={() => (idleOpen = !idleOpen)}>
                {idleOpen ? '로트 없는 옛 판 접기' : `로트 없는 옛 판 ${heldIdle.length}개`}
              </button>
            {/if}
          {/if}
        </div>
        {#if current}
          <aside class="panel" aria-label="{nameOf(current).text} 규칙 요약">
            {#key current.key}<div class="fade"><StrategyDetail s={current} {market} /></div>{/key}
          </aside>
        {/if}
      </div>
    {/if}
  {/if}
</section>

{#if viewport.narrow}
  <Sheet open={sheetOpen && current !== null} onclose={() => (sheetOpen = false)} label="{current ? nameOf(current).text : '전략'} 자세히">
    {#snippet head()}
      {#if current}
        <div class="sh-head"><span class="sh-t">{nameOf(current).text}</span><span class="sh-a">{current.version} · {current.status_text}</span></div>
      {/if}
    {/snippet}
    <div class="psheet">
      {#if current}<StrategyDetail s={current} {market} phone />{/if}
    </div>
  </Sheet>
{/if}

<style>
  .strat {
    display: grid;
    gap: 12px;
    min-width: 0;
  }

  .split {
    display: grid;
    grid-template-columns: minmax(0, 5fr) minmax(0, 7fr);
    gap: 24px;
    min-width: 0;
  }

  .list {
    display: grid;
    align-content: start;
    gap: 4px;
    min-width: 0;
  }

  .hd {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
    margin: 0 0 4px;
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
  }

  .hd small {
    font-size: var(--fs-12);
    font-weight: 400;
    color: var(--ink3);
  }

  .hd.old {
    margin-top: 24px;
  }

  .rows {
    display: grid;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto minmax(96px, auto);
    align-items: baseline;
    gap: 12px;
    box-sizing: border-box;
    width: calc(100% + 16px);
    margin: 0 -8px;
    padding: 9px 8px;
    font: inherit;
    text-align: left;
    color: inherit;
    background: none;
    border: 0;
    border-bottom: 1px solid var(--line);
    border-radius: 0;
    cursor: pointer;
    transition: background var(--dur-hover) var(--ease);
  }

  .row:hover {
    background: var(--s1);
  }

  .row.sel {
    background: var(--s2);
    border-radius: var(--r-panel);
    border-bottom-color: transparent;
  }

  .row:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: -2px;
  }

  .n {
    display: grid;
    min-width: 0;
  }

  .name {
    font-size: var(--fs-15);
    font-weight: 500;
    color: var(--ink);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .name.unknown {
    color: var(--ink3);
    font-family: var(--f-mono);
  }

  .n small {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .lots {
    font: var(--fs-13) var(--f-mono);
    color: var(--ink2);
    white-space: nowrap;
  }

  .pnl {
    font: var(--fs-14) var(--f-mono);
    text-align: right;
    white-space: nowrap;
    color: var(--ink2);
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  /* 시장 선택(자동매매 맨 위 오른쪽 끝, AutoPage .mk)이 패널 제목 줄에 얹히지 않게. */
  .panel :global(.ttl) {
    padding-right: 132px;
  }

  .panel {
    min-width: 0;
    padding: 16px 0 16px 24px;
    border-left: 1px solid var(--line);
    align-self: start;
    position: sticky;
    top: 8px;
    max-height: calc(100vh - 96px);
    overflow: auto;
  }

  .fade {
    animation: fade-in var(--dur-hover, 160ms) var(--ease, ease-out) both;
  }

  @keyframes fade-in {
    from {
      opacity: 0;
      transform: translateY(4px);
    }
  }

  .blank,
  .note,
  .stale {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .stale {
    color: var(--warn);
  }

  .plist {
    display: grid;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .sh-head {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-width: 0;
  }

  .sh-t {
    font-size: var(--fs-16);
    font-weight: 600;
    color: var(--ink);
  }

  .sh-a {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .psheet {
    display: grid;
    padding: 0 16px 24px;
  }

  @media (max-width: 1100px) {
    .split {
      grid-template-columns: minmax(0, 1fr);
    }

    .panel {
      position: static;
      max-height: none;
      padding: 16px 0 0;
      border-left: 0;
      border-top: 1px solid var(--line);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .row {
      transition: none;
    }

    .fade {
      animation: none;
    }
  }

  .more {
    background: none;
    border: 0;
    padding: 8px 0;
    font: inherit;
    font-size: var(--fs-12);
    color: var(--ink3);
    cursor: pointer;
  }
  .more:hover {
    color: var(--ink);
  }
</style>
