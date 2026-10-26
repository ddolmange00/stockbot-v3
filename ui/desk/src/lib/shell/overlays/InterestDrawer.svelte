<script lang="ts">
  /**
   * 관심 목록 드로어(C10) — 서버 `ui.interest_list.v1` 두 시장. 종목분석 머리의 [관심 목록] · 알림 센터 ④ 머리에서 연다.
   *  - 맨 위 = 연 종목(있으면): 목록에 있는지 · [넣기](메모 한 줄) / [빼기]
   *  - 시장마다 서버 순서 그대로: 순서 · 종목 · 메모 · [▲][▼](그 시장 전체 새 순서를 보냄) · [메모] · [빼기]
   *  - 기록을 못 읽으면 그 사유 한 줄(빈 목록을 "없음"으로 그리지 않음) · 읽지 못한 줄 수
   * 넣기 · 빼기 · 순서 · 거절(이미 있음 · 목록에 없음 · 너무 많음 …)은 서버가 정한다. 관심은 주문을 내지 않는다.
   * T3.7 세 목록 화면이 생기면 같은 계약을 그 화면도 그린다.
   */
  import { onMount } from 'svelte';
  import { INTEREST_MARKETS, listed, marketItems, movedOrder, type InterestItem, type InterestMarket } from '../../data/interestList';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import Drawer from '../Drawer.svelte';
  import { interestList as il } from '../interest.svelte';
  import { overlays, type OverlayEntry } from '../overlay.svelte';
  import { tip } from '../tooltip.svelte';

  let { entry, market = null, symbol = null }: { entry: OverlayEntry; market?: InterestMarket | null; symbol?: string | null } = $props();

  const MARKET_LABEL: Record<InterestMarket, string> = { KR: '국장', US: '미장' };

  const data = $derived(il.data);
  const focusIn = $derived(market && symbol ? listed(data, market, symbol) : null);
  const focusItem = $derived(market && symbol ? (marketItems(data, market).find((i) => i.symbol === symbol) ?? null) : null);
  const noteMax = $derived(data?.limits.note_max_chars ?? 200);

  let addNote = $state('');
  let editing = $state<string | null>(null);
  let editNote = $state('');

  function keyOf(i: InterestItem): string {
    return `${i.market}:${i.symbol}`;
  }

  function who(i: InterestItem): string {
    return i.name ? `${i.name} ${i.symbol}` : i.symbol;
  }

  function evidence(i: InterestItem): string {
    return [
      i.name === null && i.name_blank_reason ? `이름 없음 — ${i.name_blank_reason}` : null,
      i.added_at ? `넣은 때 ${kstStamp(i.added_at, now.ms)}` : `넣은 때 기록 없음 — ${i.added_at_blank_reason ?? ''}`,
      i.changed_at ? `마지막 변경 ${kstStamp(i.changed_at, now.ms)}` : null,
      `넣은 사람 ${i.actor}`,
      i.row_defects ? `이 종목 기록 중 읽지 못한 줄 ${i.row_defects} — 읽은 줄로 정함` : null,
    ]
      .filter((v): v is string => v !== null)
      .join(' · ');
  }

  async function add() {
    if (!market || !symbol) return;
    const note = addNote.trim();
    if (await il.send({ command: 'INTEREST_ADD', market, symbol, ...(note ? { note } : {}) })) addNote = '';
  }

  function remove(i: InterestItem) {
    void il.send({ command: 'INTEREST_REMOVE', market: i.market, symbol: i.symbol });
  }

  function move(i: InterestItem, delta: number) {
    const order = movedOrder(marketItems(data, i.market), i.symbol, delta);
    if (order) void il.send({ command: 'INTEREST_REORDER', market: i.market, symbols: order });
  }

  function startNote(i: InterestItem) {
    editing = keyOf(i);
    editNote = i.note ?? '';
  }

  async function saveNote(i: InterestItem) {
    const note = editNote.trim();
    if (await il.send({ command: 'INTEREST_NOTE', market: i.market, symbol: i.symbol, ...(note ? { note } : {}) })) editing = null;
  }

  function open(i: InterestItem, event: MouseEvent) {
    overlays.open('drawer', { type: 'symbol', market: i.market, code: i.symbol }, { returnFocus: event.currentTarget as HTMLElement });
  }

  onMount(() => {
    void il.load(true);
  });
</script>

<Drawer {entry} title="관심 목록">
  {#snippet subtitle()}
    {#if data}
      {#each INTEREST_MARKETS as m, i (m)}{i ? ' · ' : ''}{MARKET_LABEL[m]} {data.counts[m]}{/each}
      · 시장마다 {data.limits.active_max}종목까지
      {#if data.ledger.status !== 'OK'}· 기록 {say('interestLedgerStatus', data.ledger.status)}{/if}
    {:else}
      관심 목록 불러오는 중
    {/if}
  {/snippet}

  <div class="feed">
    {#if il.note}
      <p class="cause warn-t">
        {il.note}
        <button type="button" class="link" onclick={() => void il.load(true)}>다시 읽기</button>
      </p>
    {/if}

    {#if market && symbol}
      <section class="focus" aria-label="연 종목">
        <h3>{MARKET_LABEL[market]} {focusItem ? who(focusItem) : symbol}</h3>
        {#if data === null}
          <p class="none">목록을 받기 전 — 불러오는 중</p>
        {:else if focusIn === null}
          <p class="cause warn-t">관심 목록 기록을 읽지 못해 이 종목이 목록에 있는지 확인 못 함 — {data.ledger.blank_reason ?? ''}</p>
        {:else if focusItem}
          <p class="t">
            관심 {focusItem.rank}번째{#if focusItem.note} · {focusItem.note}{/if}
            <button type="button" class="link" disabled={il.busy !== null} onclick={() => remove(focusItem)}>빼기</button>
          </p>
        {:else}
          <form class="t" onsubmit={(e) => { e.preventDefault(); void add(); }}>
            <input type="text" bind:value={addNote} maxlength={noteMax} placeholder="메모 한 줄(선택)" aria-label="관심 메모" />
            <button type="submit" class="link" disabled={il.busy !== null}>관심에 넣기</button>
          </form>
        {/if}
      </section>
    {/if}

    {#if data?.ledger.status === 'UNREADABLE'}
      <p class="cause warn-t">관심 목록 기록을 읽지 못함 — 목록을 보여 줄 수 없음 · {data.ledger.blank_reason ?? ''}</p>
    {/if}
    {#if data && data.row_defects.length}
      <p class="cause" use:tip={data.row_defects.map((d) => `${d.table} ${d.key}: ${d.reason}`).join(' · ')}>
        기록 중 읽지 못한 줄 {data.row_defects.length} — 건너뛰고 읽은 줄로 목록을 정함(그 줄 때문에 빠진 종목은 없음)
      </p>
    {/if}

    {#each INTEREST_MARKETS as m (m)}
      {@const items = marketItems(data, m)}
      <section>
        <h3>{MARKET_LABEL[m]} 관심 <span class="n">{data ? items.length : '—'}</span></h3>
        {#if data === null}
          <p class="none">불러오는 중</p>
        {:else if data.ledger.status === 'UNREADABLE'}
          <p class="none">목록 없이 — 위의 사유</p>
        {:else if items.length === 0}
          <p class="none">
            {data.ledger.status === 'MISSING' ? (data.ledger.blank_reason ?? '아직 넣은 관심 종목 없음') : '이 시장 관심 종목 없음'} — 종목분석 머리의 ♡ 로 넣는다
          </p>
        {:else}
          <ol>
            {#each items as i, n (keyOf(i))}
              <li class="row">
                <span class="t">
                  <span class="rank tnum">{i.rank}</span>
                  <button type="button" class="hit who" onclick={(ev) => open(i, ev)} use:tip={evidence(i)}>{who(i)}</button>
                  {#if i.row_defects}<span class="mk">읽지 못한 줄 {i.row_defects}</span>{/if}
                  <span class="acts">
                    <button type="button" class="more" disabled={il.busy !== null || n === 0} aria-label="{who(i)} 한 칸 위로" onclick={() => move(i, -1)}>▲</button>
                    <button type="button" class="more" disabled={il.busy !== null || n === items.length - 1} aria-label="{who(i)} 한 칸 아래로" onclick={() => move(i, 1)}>▼</button>
                    <button type="button" class="more" disabled={il.busy !== null} onclick={() => startNote(i)}>메모</button>
                    <button type="button" class="more" disabled={il.busy !== null} aria-label="{who(i)} 관심에서 빼기" onclick={() => remove(i)}>빼기</button>
                  </span>
                </span>
                {#if editing === keyOf(i)}
                  <form class="t" onsubmit={(e) => { e.preventDefault(); void saveNote(i); }}>
                    <input type="text" bind:value={editNote} maxlength={noteMax} placeholder="메모 한 줄(비우면 지움)" aria-label="{who(i)} 메모" />
                    <button type="submit" class="link" disabled={il.busy !== null}>저장</button>
                    <button type="button" class="link" onclick={() => (editing = null)}>취소</button>
                  </form>
                {:else if i.note}
                  <span class="d">{i.note}</span>
                {/if}
              </li>
            {/each}
          </ol>
        {/if}
      </section>
    {/each}
  </div>

  {#snippet footer()}
    관심 목록은 주문을 내지 않습니다 — 알림 ④ 와 수집 대상에만 씁니다.
  {/snippet}
</Drawer>

<style>
  .feed {
    display: grid;
    gap: 20px;
  }

  h3 {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 8px;
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
    margin-bottom: 8px;
  }

  .n {
    font-weight: 400;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  ol {
    list-style: none;
    border-top: 1px solid var(--line);
  }

  .row {
    display: grid;
    gap: 4px;
    padding: 10px 0;
    border-bottom: 1px solid var(--line);
  }

  .t {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 8px;
    font-size: var(--fs-14);
    color: var(--ink);
  }

  .rank {
    min-width: 2ch;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .who {
    text-align: left;
    overflow-wrap: anywhere;
    border-radius: var(--r-chip);
    transition: background var(--dur-hover) var(--ease);
  }

  .who:hover {
    background: var(--s2);
  }

  .acts {
    display: flex;
    flex-wrap: wrap;
    gap: 12px;
    margin-left: auto;
  }

  .mk {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .d {
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .link,
  .more {
    font-size: var(--fs-13);
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .more {
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .link:disabled,
  .more:disabled {
    color: var(--ink3);
    text-decoration: none;
  }

  input {
    flex: 1 1 200px;
    min-width: 0;
    font-size: var(--fs-13);
    color: var(--ink);
    background: transparent;
    border: 0;
    border-bottom: 1px solid var(--line);
    padding: 4px 0;
  }

  .none,
  .cause {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .cause {
    color: var(--ink2);
  }

  /* 폰(정민님 10-26 폰 문법) — ▲ ▼ 메모 빼기 · 넣기 · 저장 단추 44px(12px 글자 → 14px), 입력 16px(폰 확대 방지) · 44px, 보조 글 13px 하한. */
  @media (max-width: 760px) {
    h3 {
      font-size: 16px;
    }

    .t {
      font-size: 15px;
    }

    .acts {
      gap: 4px;
    }

    .link,
    .more {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      min-width: 44px;
      min-height: 44px;
      font-size: 14px;
    }

    .who {
      min-height: 44px;
    }

    .mk {
      font-size: 13px;
    }

    input {
      min-height: 44px;
      font-size: 16px;
    }
  }
</style>
