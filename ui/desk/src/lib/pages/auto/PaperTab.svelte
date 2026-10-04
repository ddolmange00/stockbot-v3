<script lang="ts">
  /**
   * 자동매매 · 모의투자 — 2026-10-04 대표님 "자동매매 페이지 안에 탭 하나 신설해서 모의투자 현황 볼 수 있게"(1단계: 계좌 선택형
   * 조회 + 탭 골격). 원천 = §16 `ui.runtime_account.v1`: 두 시장 기본 모델의 `accounts[]` 에서 서버가 KIS 모의투자(`venue_kind`)로
   * 정한 계좌를 고르고, 그 계좌의 장부를 `?account=` 로 요청 때 읽는다. 구성은 Shadow 장부와 같다(보유 · 예약·주문 · 체결 · 현금) +
   * 브로커 쪽 값의 자리(서버가 선언한 공백 줄). 화면은 값을 만들지 않는다 — Shadow 대 모의 비교 수치는 백엔드 비교 모델 전까지 없다.
   * 다시 읽는 계기 = 두 시장 계좌 주제의 새 스냅샷(폴링 없음).
   */
  import { untrack } from 'svelte';
  import { demandTopics, desk } from '../../data/client.svelte';
  import { requestJson, type RequestError } from '../../data/http';
  import { MARKETS, type RuntimeMarket } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import { gapLabel } from './ledger';
  import {
    accountKey,
    accountPath,
    modeSourceWord,
    paperAccounts,
    parseAccountList,
    parsePaperBook,
    undeterminedAccounts,
    venueWord,
    type AccountSelection,
    type PaperBook,
    type VenueAccount,
  } from './paper';
  import Section from './Section.svelte';
  import ShadowBook from './ShadowBook.svelte';
  import { MARKET_WORD, controlLine, decimalDirection, decimalText, gapOf, moneyText, sourceLine } from './view';

  $effect(() => demandTopics('auto-paper', ['runtimeAccountKr', 'runtimeAccountUs']));

  /** 브로커 쪽 값의 자리(서버 `broker` 의 키 순서). */
  const BROKER_FIELDS = ['broker_cash', 'broker_cash_as_of', 'broker_order_id', 'unknown_orders', 'reconcile_divergence'] as const;

  let lists = $state.raw<Record<RuntimeMarket, AccountSelection | null>>({ KR: null, US: null });
  let listErrors = $state.raw<Record<RuntimeMarket, RequestError | null>>({ KR: null, US: null });
  let listSeq = 0;

  let chosen = $state<string | null>(null);
  let book = $state.raw<PaperBook | null>(null);
  let bookError = $state.raw<RequestError | null>(null);
  let bookLoading = $state(false);
  let bookSeq = 0;

  const snapshots = $derived(`${desk.runtimeAccountKr.env?.snapshot_id ?? ''}|${desk.runtimeAccountUs.env?.snapshot_id ?? ''}`);

  function loadLists() {
    const mine = ++listSeq;
    for (const m of MARKETS) {
      void requestJson(accountPath(m), { method: 'GET' }, parseAccountList).then((got) => {
        if (mine !== listSeq) return;
        if (got.ok) {
          lists = { ...lists, [m]: got.value };
          listErrors = { ...listErrors, [m]: null };
        } else {
          listErrors = { ...listErrors, [m]: got.error };
        }
      });
    }
  }

  $effect(() => {
    void snapshots;
    loadLists();
  });

  const loaded = $derived(MARKETS.every((m) => lists[m] !== null || listErrors[m] !== null));
  const known = $derived(MARKETS.map((m) => lists[m]?.accounts ?? []));
  const missingList = $derived(MARKETS.filter((m) => lists[m] !== null && lists[m]?.accounts === null));
  const paper = $derived(paperAccounts(known));
  const undetermined = $derived(undeterminedAccounts(known));
  const selected = $derived<VenueAccount | null>(paper.find((a) => accountKey(a) === chosen) ?? paper[0] ?? null);

  function loadBook(account: VenueAccount) {
    const mine = ++bookSeq;
    bookLoading = true;
    void requestJson(accountPath(account.market, account.account_id), { method: 'GET' }, parsePaperBook).then((got) => {
      if (mine !== bookSeq) return;
      bookLoading = false;
      if (got.ok) {
        book = got.value;
        bookError = null;
      } else {
        bookError = got.error;
      }
    });
  }

  /** 다시 읽는 계기 = 고른 계좌 · 두 시장 계좌 주제의 새 스냅샷(목록을 다시 받아 객체만 바뀐 것은 계기가 아니다). */
  const selectedKey = $derived(selected ? accountKey(selected) : null);

  $effect(() => {
    void snapshots;
    if (selectedKey === null) {
      book = null;
      return;
    }
    const account = untrack(() => selected);
    if (account) loadBook(account);
  });

  function isBrokerField(field: string): boolean {
    return (BROKER_FIELDS as readonly string[]).includes(field);
  }

  const shown = $derived(book !== null && selected !== null && book.selection.account_id === selected.account_id && book.env.data.market === selected.market ? book : null);

  function errorText(e: RequestError): string {
    return `${e.status ? `${e.status} ` : ''}${e.code} — ${e.message}`;
  }

  /** 브로커 칸 값 — 문자열(금액·시각)만 그린다. 그 밖의 값이 오면 화면이 아직 표기를 모른다고 적는다(값을 만들지 않음). */
  function brokerCell(field: (typeof BROKER_FIELDS)[number], value: unknown, currency: string | null): string {
    if (field === 'broker_cash' && typeof value === 'string') return moneyText(value, currency);
    if (field === 'broker_cash_as_of' && typeof value === 'string') return kstStamp(value, now.minute);
    if (typeof value === 'string') return value;
    return '값 있음 — 화면 표기 미정';
  }
</script>

<div class="paper">
  {#if !loaded}
    <SkLines lines={6} />
  {:else}
    <!-- 요약(맨 위): 모의투자 계좌 수 · 선택 계좌 · 원천 -->
    <div class="summary">
      {#if paper.length === 0}
        <p class="lead">모의투자 계좌 미연결(앱키 등록·모의 venue 가동 전)</p>
      {:else}
        <p class="lead">
          KIS 모의투자 계좌 {paper.length}개{#if selected} · {MARKET_WORD[selected.market]} {selected.account_id}{/if}
        </p>
      {/if}
      {#each MARKETS as m (m)}
        {#if listErrors[m]}
          <p class="dim">{MARKET_WORD[m]} 계좌 목록 조회 실패 · {errorText(listErrors[m]!)}</p>
        {/if}
      {/each}
      {#each missingList as m (m)}
        <ContractGap field="{MARKET_WORD[m]} 계좌 목록" reason="서버가 계좌 목록(accounts)을 아직 싣지 않음 — 계좌 선택 계약 이전 서버" compact />
      {/each}
      {#each undetermined as a (accountKey(a))}
        <p class="dim">실행 장소 미확인 계좌 {MARKET_WORD[a.market]} {a.account_id}{a.blank_reason ? ` — ${a.blank_reason}` : ''}</p>
      {/each}
    </div>

    {#if paper.length > 1}
      <div class="toggle" role="group" aria-label="모의투자 계좌">
        {#each paper as a (accountKey(a))}
          <button type="button" class="chip" aria-pressed={selected !== null && accountKey(selected) === accountKey(a)} onclick={() => (chosen = accountKey(a))}>{MARKET_WORD[a.market]} {a.account_id}</button>
        {/each}
      </div>
    {/if}

    {#if selected}
      {#if bookError && !shown}
        <p class="dim">장부 조회 실패 · {errorText(bookError)} <button type="button" class="link" onclick={() => selected && loadBook(selected)}>다시</button></p>
      {:else if !shown}
        <SkLines lines={6} />
      {:else}
        {@const d = shown.env.data}
        {@const sel = shown.selection}
        {@const src = sourceLine(d.runtime_source)}
        {@const ctl = controlLine(d.control, d.account_blank_reason)}
        {@const rest = d.gaps.filter((g) => !isBrokerField(g.field))}
        <p class="source tone-{src.tone}" use:tip={src.tip}><span class="dot" aria-hidden="true"></span>{MARKET_WORD[d.market]} 러너 원천 · {src.text}{bookLoading ? ' · 다시 받는 중' : ''}</p>

        <Section id="paper-cash" eyebrow="현금" title="모의투자 장부 현금" meta={{ tone: ctl.tone, text: ctl.text, tip: ctl.tip }}>
          <p class="sub">
            계좌 {selected.account_id} · {venueWord(selected.venue_kind)}{#if selected.execution_mode} · 실행 모드 {selected.execution_mode}{/if}{#if modeSourceWord(selected.execution_mode_source)} (근거 {modeSourceWord(selected.execution_mode_source)}){/if}
          </p>
          {#if d.account}
            {@const a = d.account}
            <dl class="readout">
              <div><dt>현금</dt><dd class="tnum">{moneyText(a.cash, a.currency)}</dd></div>
              <div><dt>예약</dt><dd class="tnum">{moneyText(a.reserved, a.currency)}</dd></div>
              <div><dt>투입</dt><dd class="tnum">{moneyText(a.deployed, a.currency)}</dd></div>
              <div><dt>누적 실현 손익</dt><dd class="tnum dir-{decimalDirection(a.realized_pnl)}">{moneyText(a.realized_pnl, a.currency)}</dd></div>
              <div><dt>누적 수수료</dt><dd class="tnum">{moneyText(a.accrued_fee, a.currency)}</dd></div>
              <div><dt>시작 자본</dt><dd class="tnum">{moneyText(a.opening, a.currency)}</dd></div>
              {#if d.valuation?.nav_mark}<div><dt>평가 NAV</dt><dd class="tnum">{decimalText(d.valuation.nav_mark)}</dd></div>{/if}
            </dl>
          {:else}
            <p class="dim">{d.account_blank_reason ?? '계좌 사유 미제공'}</p>
          {/if}
        </Section>

        <Section id="paper-broker" eyebrow="브로커" title="브로커 쪽 값">
          {#if sel.broker === null}
            <p class="dim">{sel.broker_blank_reason ?? '브로커 값 자리 없음 — 사유 미제공'}</p>
          {:else}
            {@const broker = sel.broker}
            <div class="gaps">
              {#each BROKER_FIELDS as f (f)}
                {#if broker[f] === null}
                  {@const g = gapOf(d.gaps, f)}
                  <ContractGap field={gapLabel(f)} reason={g?.reason ?? '서버가 사유를 싣지 않음'} compact />
                {:else}
                  <p class="kv"><span class="k">{gapLabel(f)}</span> <span class="tnum">{brokerCell(f, broker[f], d.account?.currency ?? null)}</span></p>
                {/if}
              {/each}
            </div>
          {/if}
        </Section>

        <Section id="paper-book" eyebrow="장부" title="보유 · 주문 · 체결">
          <ShadowBook {d} />
        </Section>

        {#if rest.length}
          <div class="gaps">{#each rest as g (g.field)}<ContractGap field={gapLabel(g.field)} reason={g.reason} compact />{/each}</div>
        {/if}
      {/if}
    {/if}
  {/if}
</div>

<style>
  .paper {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--sp-24);
    min-width: 0;
  }

  .summary {
    display: grid;
    gap: 4px;
  }

  .lead {
    margin: 0;
    font-size: var(--fs-16);
    font-weight: 600;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .dim,
  .sub {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .sub {
    margin-bottom: 10px;
  }

  .source {
    display: flex;
    align-items: baseline;
    gap: 6px;
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .dot {
    flex: none;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--ink3);
    transform: translateY(-1px);
  }

  .tone-warn .dot {
    background: var(--warn);
  }

  .tone-crit .dot {
    background: var(--crit);
  }

  .toggle {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .chip {
    font-size: var(--fs-13);
    color: var(--ink2);
    background: none;
    border: 1px solid var(--line);
    border-radius: 999px;
    padding: 4px 12px;
    cursor: pointer;
  }

  .chip[aria-pressed='true'] {
    color: var(--ink);
    border-color: var(--ink2);
  }

  .readout {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 28px;
    margin: 0;
  }

  .readout div {
    display: grid;
    gap: 2px;
  }

  .readout dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .readout dd {
    margin: 0;
    font-size: var(--fs-16);
    color: var(--ink);
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  .gaps {
    display: grid;
    gap: 2px;
  }

  .kv {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .kv .k {
    color: var(--ink3);
  }

  .link {
    padding: 0;
    font: inherit;
    color: var(--ink2);
    text-decoration: underline;
    background: none;
    border: 0;
    cursor: pointer;
  }
</style>
