<script lang="ts">
  /**
   * 관심 서브탭(정민님 손 — C10 원장, DESK-1018 §3.7, `ui.lists.v1` 의 `interest`). 표 = 순서 · 종목(지정 표지 · 최근 알림) · 메모 ·
   * 현재가 · 오늘 % · 최신 공시 · 뉴스 한 줄 · 다음 일정 · 봇 좌표(그 종목이 봇의 워치 · 후보 · 보유인지 — 서버 `on[]`).
   * 넣기는 종목분석 머리의 ♥ · 종목 검색, 순서 · 메모는 [관심 편집] 서랍(같은 원장 명령). 원장을 못 읽으면 목록을 "없음"으로 그리지 않고
   * 서버 사유를 적는다. 관심은 주문을 내지 않는다(알림 ④ · 수집 대상).
   * 폰(≤ 760px, 정민님 10-26 "모바일은 … 조밀조밀 보여줄 필요가 없을거같다"): 한 종목 = 한 행(`PhoneRow` — 종목명 · 코드 | 현재가(오늘 등락
   * 색), 작은 줄 = 오늘 %, 회색 줄 = 다음 일정 · 없으면 최신 공시 · 뉴스 · 없으면 그 까닭). 누르면 아래 시트에 표 한 줄의 칸 전부(순서 · 표지 ·
   * 최근 알림 · 메모 · 현재가 · 오늘 · 공시 · 뉴스 · 다음 일정 · 봇 좌표)와 [종목 화면 열기] · [관심에서 빼기](한 번 더 눌러 확인 — 같은 원장 명령).
   * 10-27 폰 문법(정민님 "저런느낌좋아"): 줄 앞 원(이름 첫 글자 · 미장 티커), 앞 12종목 + [더 보기].
   */
  import { untrack } from 'svelte';
  import type { InterestRow } from '../../data/lists';
  import { exposeLive } from '../../data/client.svelte';
  import { kstStamp, pct } from '../../format';
  import { say } from '../../glossary';
  import { analysisPath } from '../../nav';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import { interestList as il } from '../../shell/interest.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import Sheet from '../../shell/Sheet.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import FactList, { type Fact } from '../../widgets/FactList.svelte';
  import { firstShown, moreLabel, nextShown } from '../../widgets/phoneList';
  import PhoneMore from '../../widgets/PhoneMore.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import { leadOf } from '../auto/ledgerPhone';
  import { viewport } from '../../shell/viewport.svelte';
  import Section from '../auto/Section.svelte';
  import StockDetail from '../stock/detail/StockDetail.svelte';
  import { priceText } from '../analysis/view';
  import { listsQuery } from './listsQuery.svelte';
  import { discoverState as st } from './state.svelte';

  // follow()는 load()가 `loading`을 읽고 쓴다 — 효과가 그 상태를 의존으로 잡지 않게(무한 갱신 effect_update_depth_exceeded, 10-21).
  $effect(() => {
    const m = st.market;
    return untrack(() => listsQuery.follow(m));
  });
  // 넣기 · 빼기는 원장 명령 문(토큰은 관심 목록 GET 이 준다).
  $effect(() => {
    void untrack(() => il.load());
  });

  const d = $derived(listsQuery.env[st.market]?.data ?? null);
  const items = $derived(d?.interest.items ?? []);
  /** 관심 행을 서버가 싣지 못한 까닭(원장은 읽었으나 행을 꾸리지 못함) — null 이면 행이 있다. */
  const itemsWhy = $derived(d && d.interest.items === null ? (d.interest.items_blank_reason ?? '관심 행을 꾸리지 못함 — 서버가 사유를 싣지 않음') : null);
  const ON_LABEL: Readonly<Record<string, string>> = { WATCH: '워치', CANDIDATE: '후보', HELD: '보유' };
  const stamp = (iso: string | null) => (iso ? kstStamp(iso, now.minute) : '—');

  $effect(() => {
    if (!items.length) return;
    return exposeLive('LIST', items.map((r) => ({ market: st.market, symbol: r.symbol })));
  });

  let busy = $state<string | null>(null);
  async function remove(r: InterestRow) {
    busy = r.symbol;
    await il.send({ command: 'INTEREST_REMOVE', market: st.market, symbol: r.symbol });
    busy = null;
    void listsQuery.load(st.market);
  }

  // ── 폰: 행 · 시트 ──
  const phone = $derived(viewport.narrow);
  let picked = $state.raw<InterestRow | null>(null);
  let sheetOpen = $state(false);
  /** [관심에서 빼기]를 한 번 누른 종목 — 한 번 더 누르면 빼기 명령. */
  let confirming = $state<string | null>(null);
  function openRow(r: InterestRow) {
    picked = r;
    confirming = null;
    sheetOpen = true;
  }
  /** 앞 12종목 — [더 보기]는 나머지 전부(관심은 손으로 넣은 목록). null = 앞 12종목. */
  const FIRST = 12;
  let openN = $state<number | null>(null);
  // 시장을 바꾸면 앞 12종목부터.
  $effect(() => {
    void st.market;
    openN = null;
  });
  const shownN = $derived(openN ?? firstShown(items.length, FIRST));
  const moreText = $derived(moreLabel(items.length, shownN, FIRST));
  const toneOf = (r: InterestRow): 'up' | 'down' | null =>
    r.quote?.change_pct === null || r.quote?.change_pct === undefined ? null : r.quote.change_pct > 0 ? 'up' : r.quote.change_pct < 0 ? 'down' : null;
  const eventText = (r: InterestRow) => (r.next_event ? `${r.next_event.date} ${say('calendarKind', r.next_event.kind, r.next_event.title ?? r.next_event.kind)}` : null);
  /** 행의 회색 줄 — 다음 일정, 없으면 최신 공시 · 뉴스, 둘 다 없으면 그 까닭(서버 문장). */
  function rowLine(r: InterestRow): string {
    const ev = eventText(r);
    if (ev) return `다음 일정 ${ev}`;
    if (r.latest_news) return r.latest_news.title;
    return r.why.next_event ?? r.why.latest_news ?? '예정된 일정 · 최근 공시 없음';
  }
  function rowFacts(r: InterestRow): Fact[] {
    return [
      { label: '현재가', value: r.quote ? priceText(r.quote.price) : null, why: r.why.quote ?? '시세 없음', hint: r.quote ? `${r.quote.source}${r.quote.as_of ? ` · ${stamp(r.quote.as_of)}` : ''}` : null },
      { label: '오늘', value: r.quote && r.quote.change_pct !== null ? pct(r.quote.change_pct) : null, why: r.quote?.change_pct_blank_reason ?? r.why.quote ?? '등락 없음', tone: toneOf(r) },
      { label: '순서', value: String(r.rank) },
      { label: '표지', value: r.flags === null ? null : r.flags.length ? r.flags.map((f) => f.text).join(' · ') : '없음', why: r.why.flags ?? '표지 읽지 못함' },
      { label: '최근 알림', value: r.latest_alert ? `${say('alertKind', r.latest_alert.kind, '알림')}${r.latest_alert.muted ? ' · 끈 알림' : ''}` : null, why: r.why.latest_alert ?? '최근 알림 없음', hint: r.latest_alert ? stamp(r.latest_alert.at) : null },
      { label: '메모', value: r.note, why: '메모 없음' },
      { label: '최신 공시 · 뉴스', value: r.latest_news?.title ?? null, why: r.why.latest_news ?? '최근 공시 · 뉴스 없음', hint: r.latest_news ? stamp(r.latest_news.at) : null },
      { label: '다음 일정', value: eventText(r), why: r.why.next_event ?? '예정된 일정 없음' },
      { label: '봇 좌표', value: r.on === null ? null : r.on.length ? r.on.map((o) => ON_LABEL[o] ?? o).join(' · ') : '봇 목록 밖', why: r.why.on ?? '봇 목록을 읽지 못함' },
    ];
  }
</script>

<div class="bar">
  <Segmented
    label="시장"
    options={[
      { id: 'KR', label: '국장' },
      { id: 'US', label: '미장' },
    ]}
    value={st.market}
    onchange={(id) => (st.market = id as 'KR' | 'US')}
  />
  <button type="button" class="tb" onclick={(e) => overlays.open('drawer', { type: 'interest', market: st.market, symbol: null }, { returnFocus: e.currentTarget as HTMLElement })}>관심 편집</button>
  {#if il.note}<span class="warn">{il.note}</span>{/if}
  <!-- 수집기 사본(G2-T3 M4) — 쓰지 못했거나 읽지 못해 그대로 둔 때만, 서버 문장 그대로. 기록 파일이 아직 없음
       (KEPT_LEDGER_MISSING = 넣은 종목 0, 10-26 폰 점검의 주황 경고)은 경고가 아니다 — 빈 목록은 아래 구획이 말한다. -->
  {#if il.data?.collector_copy && il.data.collector_copy.status !== 'WRITTEN' && il.data.collector_copy.status !== 'KEPT_LEDGER_MISSING'}
    <span class="warn" use:tip={il.data.collector_copy.reason}>{il.data.collector_copy.text}</span>
  {/if}
</div>

{#if listsQuery.error[st.market] && !d}
  <p class="warn">목록을 받지 못함 — {listsQuery.error[st.market]}</p>
{:else if !d}
  <SkLines lines={8} />
{:else}
  <Section id="ls-interest" title="관심" meta={{ tone: d.interest.ledger.status === 'UNREADABLE' ? 'warn' : 'muted', text: d.interest.ledger.status === 'UNREADABLE' ? '관심 기록을 읽지 못함' : `${items.length}종목` }}>
    {#if d.interest.ledger.status === 'UNREADABLE'}
      <p class="warn">관심 기록을 읽지 못해 목록을 그리지 않음 — {d.interest.ledger.blank_reason ?? '서버가 사유를 싣지 않음'}</p>
    {:else if itemsWhy}
      <p class="warn">{itemsWhy}</p>
    {:else if items.length === 0}
      <!-- 빈 목록 = 한 마디. 기록 파일이 아직 없음(MISSING)의 서버 문장은 넣는 방법 안내라 화면 · 툴팁에 올리지 않는다(조작 안내 금지). -->
      <p class="blank" use:tip={d.interest.ledger.status === 'MISSING' ? null : d.interest.ledger.blank_reason}>관심 종목 없음</p>
    {:else if phone}
      <!-- 10-27 폰 문법: 앞 원(이름 첫 글자 · 미장 티커) · 앞 12종목 + [더 보기](관심 순서 그대로). -->
      <div class="plist" aria-label="관심 목록">
        {#each items.slice(0, shownN) as r (r.symbol)}
          <PhoneRow
            title={r.name ?? r.symbol}
            aside={r.symbol}
            lead={leadOf(r.name ?? r.symbol, r.symbol)}
            line={rowLine(r)}
            value={r.quote ? priceText(r.quote.price) : '—'}
            valueTone={toneOf(r)}
            note={r.quote ? (r.quote.change_pct === null ? '등락 없음' : pct(r.quote.change_pct)) : '시세 없음'}
            label="{r.name ?? r.symbol} 자세히"
            onopen={() => openRow(r)}
          />
        {/each}
      </div>
      {#if moreText}<PhoneMore text={moreText} onclick={() => (openN = nextShown(items.length, shownN, FIRST, items.length))} />{/if}
    {:else}
      <div class="tbl" role="table" aria-label="관심 목록">
        <div class="tr head" role="row">
          <span class="num" role="columnheader">순서</span>
          <span role="columnheader">종목</span>
          <span class="num" role="columnheader">현재가 · 오늘</span>
          <span role="columnheader">최신 공시 · 뉴스</span>
          <span role="columnheader">다음 일정</span>
          <span role="columnheader">봇 좌표</span>
          <span role="columnheader"></span>
        </div>
        {#each items as r (r.symbol)}
          <div class="tr" role="row">
            <span class="num tnum" role="cell">{r.rank}</span>
            <span role="cell" class="who">
              <button type="button" class="link" onclick={() => router.navigate(analysisPath(st.market, r.symbol))}>{r.name ?? r.symbol}</button>
              <span class="dim">{r.symbol}</span>
              {#if r.flags === null}<span class="flag dim" use:tip={r.why.flags ?? null}>표지 읽지 못함</span>{:else}{#each r.flags as f (f.code)}<span class="flag">{f.text}</span>{/each}{/if}
              {#if r.latest_alert}<span class="alert" class:muted={r.latest_alert.muted} use:tip={`${stamp(r.latest_alert.at)}${r.latest_alert.muted ? ' · 끈 알림' : ''}`}>● {say('alertKind', r.latest_alert.kind, '알림')}</span>{/if}
              {#if r.note}<span class="note">{r.note}</span>{/if}
            </span>
            <span class="num tnum" role="cell" use:tip={r.why.quote ?? null}>
              {#if r.quote}{priceText(r.quote.price)} <span class:up={(r.quote.change_pct ?? 0) > 0} class:down={(r.quote.change_pct ?? 0) < 0}>{#if r.quote.change_pct === null}<span class="dim why">{r.quote.change_pct_blank_reason ?? '등락 없음'}</span>{:else}{pct(r.quote.change_pct)}{/if}</span>{:else}<span class="dim why">{r.why.quote ?? '시세 없음'}</span>{/if}
            </span>
            <span role="cell" use:tip={r.latest_news ? stamp(r.latest_news.at) : null}>{#if r.latest_news}{r.latest_news.title}{:else}<span class="dim why">{r.why.latest_news ?? '최근 공시 · 뉴스 없음'}</span>{/if}</span>
            <span role="cell">{#if r.next_event}{r.next_event.date} {say('calendarKind', r.next_event.kind, r.next_event.title ?? r.next_event.kind)}{:else}<span class="dim why">{r.why.next_event ?? '예정된 일정 없음'}</span>{/if}</span>
            {#if r.on === null}<span role="cell" class="dim" use:tip={r.why.on ?? null}>봇 목록을 읽지 못함</span>{:else}<span role="cell">{r.on.length ? r.on.map((o) => ON_LABEL[o] ?? o).join(' · ') : '봇 목록 밖'}</span>{/if}
            <span role="cell"><button type="button" class="tb" disabled={busy === r.symbol} onclick={() => remove(r)}>빼기</button></span>
          </div>
        {/each}
      </div>
    {/if}
  </Section>
{/if}

{#if phone && picked}
  {@const r = picked}
  <Sheet open={sheetOpen} onclose={() => (sheetOpen = false)} label="{r.name ?? r.symbol} 관심">
    <div class="sb">
      <!-- 공용 종목 상세(시안 A+ · 정보 | AI 판단): 정보 탭 = 관심 칸 그대로 + 소식, AI 판단 탭 = 후보였던 세션의 검수(없으면 서버 말). -->
      <StockDetail
        market={st.market}
        symbol={r.symbol}
        place="interest"
        phone
        head={{
          name: r.name ?? r.symbol,
          code: r.symbol,
          sub: `관심 ${r.rank}번째${r.on && r.on.length ? ` · 봇 ${r.on.map((o) => ON_LABEL[o] ?? o).join(' · ')}` : ''}`,
          big: { text: r.quote ? priceText(r.quote.price) : '—', hint: r.quote ? null : (r.why.quote ?? '시세 없음') },
          small: { text: r.quote && r.quote.change_pct !== null ? pct(r.quote.change_pct) : '등락 없음', tone: toneOf(r), hint: r.quote?.change_pct_blank_reason ?? null },
        }}
        mark={r.quote?.price ?? null}
      >
        {#snippet top()}<FactList facts={rowFacts(r)} label="관심 종목 칸" />{/snippet}
        {#snippet acts()}
          <div class="stack">
            <button
              type="button"
              class="go press"
              onclick={() => {
                sheetOpen = false;
                router.navigate(analysisPath(st.market, r.symbol));
              }}>종목 화면 열기</button
            >
            {#if confirming === r.symbol}
              <p class="ask">이 종목을 관심에서 뺄까요?</p>
              <div class="two">
                <button type="button" class="go press" onclick={() => (confirming = null)}>그대로 두기</button>
                <button
                  type="button"
                  class="go press danger"
                  disabled={busy === r.symbol}
                  onclick={async () => {
                    await remove(r);
                    confirming = null;
                    sheetOpen = false;
                  }}>{busy === r.symbol ? '빼는 중' : '빼기 확인'}</button
                >
              </div>
            {:else}
              <button type="button" class="go press quiet" onclick={() => (confirming = r.symbol)}>관심에서 빼기</button>
            {/if}
            {#if il.note}<p class="warn">{il.note}</p>{/if}
          </div>
        {/snippet}
      </StockDetail>
    </div>
  </Sheet>
{/if}

<style>
  .why {
    font-size: var(--fs-12);
  }

  .bar {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 12px;
    align-items: center;
    padding: 4px 0 8px;
  }

  .tbl {
    display: grid;
  }

  .tr {
    display: grid;
    grid-template-columns: 3rem minmax(12rem, 2fr) minmax(7rem, 1fr) minmax(12rem, 2fr) minmax(8rem, 1.2fr) minmax(6rem, 1fr) 4rem;
    gap: 8px;
    align-items: baseline;
    padding: 6px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
  }

  .tr.head {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .who {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 8px;
    align-items: baseline;
  }

  .num {
    text-align: right;
  }

  .dim,
  .blank,
  .note,
  .alert {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .alert.muted {
    opacity: 0.6;
  }

  .flag,
  .warn {
    color: var(--warn, var(--ink2));
    font-size: var(--fs-12);
  }

  .link {
    all: unset;
    cursor: pointer;
    font-weight: 600;
  }

  .link:focus-visible {
    outline: 2px solid var(--accent);
  }

  .tb {
    font: inherit;
    font-size: var(--fs-12);
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  .plist {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    border-top: 1px solid var(--line);
  }

  .stack {
    display: grid;
    gap: 10px;
    width: 100%;
  }

  .sb {
    display: grid;
    gap: 10px;
    padding: 0 16px 24px;
  }

  .sb > :global(dl) {
    margin-bottom: 6px;
  }

  .go {
    min-height: 48px;
    border: 0;
    border-radius: var(--r-ctl);
    background: var(--s2);
    font: inherit;
    font-size: 15px;
    font-weight: 600;
    color: var(--ink);
    cursor: pointer;
  }

  .go.quiet {
    background: none;
    border: 1px solid var(--line2);
    color: var(--ink2);
    font-weight: 500;
  }

  .go.danger {
    background: var(--ink);
    color: var(--bg);
  }

  .go:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }

  .two {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
  }

  .ask {
    margin: 4px 0 0;
    font-size: 14px;
    color: var(--ink2);
  }

  @media (max-width: 760px) {
    .bar {
      gap: 8px;
    }

    .tb {
      min-height: 44px;
      padding: 0 14px;
      font-size: 15px;
    }

    .warn,
    .blank {
      font-size: 13px;
    }
  }
</style>
