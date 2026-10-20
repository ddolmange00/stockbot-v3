<script lang="ts">
  /**
   * 자동매매 · 모의투자 — 2026-10-04 대표님 "자동매매 페이지 안에 탭 하나 신설해서 모의투자 현황 볼 수 있게".
   * 1단계: 계좌 선택형 조회(§16 `ui.runtime_account.v1` `accounts[]` 에서 서버가 KIS 모의투자로 정한 계좌, 장부는 `?account=`).
   * 2단계(DESK2): 맨 위 = 대회 수익률 · 수상 조건 4개(`ui.runtime_paper.v1` `contest`), 그 아래 모의 venue 상태 · 브로커 현금,
   * 장부(ShadowBook 재사용), 확인 필요 주문 · 대사 불일치, Shadow 대비 비교(`ui.runtime_venue_compare.v1`).
   * 러너 쪽(LIVE-13 후속): 러너 상태 파일 `paper_account_status.json` 투영(`ui.runtime_paper_accounts.v1`) — 계좌가 없을 때의
   * "모의 계좌 미선언"과 그 사유, 계좌마다 러너 편입 · 제외와 사유, 장부 개설 기록. 계좌 목록이 KIS 모의투자로 싣지 않은 러너 · 선언
   * 계좌도 숨기지 않는다(데스크와 자동매매가 어긋나는 자리).
   * 화면은 값을 만들지 않는다 — 누계 · 진행 · 수익률 · 차이는 서버 값, 없는 값은 서버 사유 그대로.
   * 다시 읽는 계기 = 두 시장 계좌 주제의 새 스냅샷(폴링 없음).
   */
  import { untrack } from 'svelte';
  import { demandTopics, desk } from '../../data/client.svelte';
  import { requestJson, type RequestError } from '../../data/http';
  import { MARKETS, type RuntimeMarket } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { NO_REASON, reasonText } from '../../blank';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Term from '../../widgets/Term.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import { gapLabel, shareText } from './ledger';
  import {
    CONDITION_ROWS,
    accountKey,
    accountPath,
    comparePath,
    conditionText,
    modeSourceWord,
    paperAccounts,
    paperAccountsPath,
    paperPath,
    parseAccountList,
    parseCompareModel,
    parsePaperAccountsModel,
    parsePaperBook,
    parsePaperModel,
    runnerRow,
    signedText,
    undeterminedAccounts,
    unlistedRunnerAccounts,
    venueWord,
    type AccountSelection,
    type CompareEnvelope,
    type Condition,
    type PaperAccountsEnvelope,
    type PaperBook,
    type PaperEnvelope,
    type RunnerAccount,
    type VenueAccount,
  } from './paper';
  import Section from './Section.svelte';
  import ShadowBook from './ShadowBook.svelte';
  import { MARKET_WORD, controlLine, decimalDirection, decimalText, moneyText, sourceLine } from './view';

  let { market }: { market: RuntimeMarket } = $props();

  $effect(() => demandTopics('auto-paper', ['runtimeAccountKr', 'runtimeAccountUs']));

  /** 계정 모델의 브로커 자리(1단계) — 2단계부터 값은 `ui.runtime_paper.v1` 이 싣는다. */
  const BROKER_FIELDS = ['broker_cash', 'broker_cash_as_of', 'broker_order_id', 'unknown_orders', 'reconcile_divergence'] as const;

  let lists = $state.raw<Record<RuntimeMarket, AccountSelection | null>>({ KR: null, US: null });
  let listErrors = $state.raw<Record<RuntimeMarket, RequestError | null>>({ KR: null, US: null });
  let runnerModel = $state.raw<PaperAccountsEnvelope | null>(null);
  let runnerError = $state.raw<RequestError | null>(null);
  let listSeq = 0;

  let chosen = $state<string | null>(null);
  let book = $state.raw<PaperBook | null>(null);
  let bookError = $state.raw<RequestError | null>(null);
  let paperModel = $state.raw<PaperEnvelope | null>(null);
  let paperError = $state.raw<RequestError | null>(null);
  let compare = $state.raw<CompareEnvelope | null>(null);
  let compareError = $state.raw<RequestError | null>(null);
  let bookLoading = $state(false);
  let bookSeq = 0;

  const snapshots = $derived(`${desk.runtimeAccountKr.env?.snapshot_id ?? ''}|${desk.runtimeAccountUs.env?.snapshot_id ?? ''}`);

  function loadLists() {
    const mine = ++listSeq;
    void requestJson(paperAccountsPath(), { method: 'GET' }, parsePaperAccountsModel).then((got) => {
      if (mine !== listSeq) return;
      if (got.ok) {
        runnerModel = got.value;
        runnerError = null;
      } else {
        runnerError = got.error;
      }
    });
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

  const loaded = $derived(MARKETS.every((m) => lists[m] !== null || listErrors[m] !== null) && (runnerModel !== null || runnerError !== null));
  const known = $derived(MARKETS.map((m) => lists[m]?.accounts ?? []));
  const missingList = $derived(MARKETS.filter((m) => lists[m] !== null && lists[m]?.accounts === null));
  /** 시장 = 자동매매 맨 위 한 곳의 선택(정보구조 v2) — 그 시장의 KIS 모의투자 계좌만. 다른 시장 계좌는 수만 알린다. */
  const paperAll = $derived(paperAccounts(known));
  const paper = $derived(paperAll.filter((a) => a.market === market));
  const otherMarket = $derived(paperAll.filter((a) => a.market !== market));
  const undetermined = $derived(undeterminedAccounts(known));
  const selected = $derived<VenueAccount | null>(paper.find((a) => accountKey(a) === chosen) ?? paper[0] ?? null);
  /** 러너 상태 파일 투영(서버 판정 그대로) · 고른 계좌의 러너 줄 · 계좌 목록에 모의투자로 없는 러너 · 선언 계좌. */
  const rm = $derived(runnerModel?.data ?? null);
  const selectedRunner = $derived<RunnerAccount | null>(selected ? runnerRow(rm, selected) : null);
  const unlisted = $derived(unlistedRunnerAccounts(rm, paperAll).filter((r) => r.market === null || r.market === market));

  /** 고른 계좌의 세 응답(장부 · 모의 모델 · 비교)을 함께 다시 읽는다 — 늦게 온 이전 계좌 응답은 버린다. */
  function loadAccount(account: VenueAccount) {
    const mine = ++bookSeq;
    bookLoading = true;
    let pending = 3;
    const done = () => {
      pending -= 1;
      if (pending === 0) bookLoading = false;
    };
    void requestJson(accountPath(account.market, account.account_id), { method: 'GET' }, parsePaperBook).then((got) => {
      if (mine !== bookSeq) return;
      if (got.ok) {
        book = got.value;
        bookError = null;
      } else {
        bookError = got.error;
      }
      done();
    });
    void requestJson(paperPath(account.market, account.account_id), { method: 'GET' }, parsePaperModel).then((got) => {
      if (mine !== bookSeq) return;
      if (got.ok) {
        paperModel = got.value;
        paperError = null;
      } else {
        paperError = got.error;
      }
      done();
    });
    void requestJson(comparePath(account.market, account.account_id), { method: 'GET' }, parseCompareModel).then((got) => {
      if (mine !== bookSeq) return;
      if (got.ok) {
        compare = got.value;
        compareError = null;
      } else {
        compareError = got.error;
      }
      done();
    });
  }

  /** 다시 읽는 계기 = 고른 계좌 · 두 시장 계좌 주제의 새 스냅샷(목록을 다시 받아 객체만 바뀐 것은 계기가 아니다). */
  const selectedKey = $derived(selected ? accountKey(selected) : null);

  $effect(() => {
    void snapshots;
    if (selectedKey === null) {
      book = null;
      paperModel = null;
      compare = null;
      return;
    }
    const account = untrack(() => selected);
    if (account) loadAccount(account);
  });

  function isBrokerField(field: string): boolean {
    return (BROKER_FIELDS as readonly string[]).includes(field);
  }

  const mineOf = <T extends { data: { account_id: string | null; market: RuntimeMarket } }>(x: T | null): T | null =>
    x !== null && selected !== null && x.data.account_id === selected.account_id && x.data.market === selected.market ? x : null;

  const shown = $derived(book !== null && selected !== null && book.selection.account_id === selected.account_id && book.env.data.market === selected.market ? book : null);
  const pm = $derived(mineOf(paperModel)?.data ?? null);
  const cmp = $derived(mineOf(compare)?.data ?? null);

  function errorText(e: RequestError): string {
    return `${e.status ? `${e.status} ` : ''}${e.code} — ${e.message}`;
  }

  function stamp(iso: string | null): string {
    return iso ? kstStamp(iso, now.minute) : '시각 없음';
  }

  /** 진행 막대 폭 — 서버 진행 bp 를 %로 옮김(값 계산 아님). */
  function barWidth(c: Condition): string {
    return `${Math.min(10_000, Math.max(0, c.progress_bp ?? 0)) / 100}%`;
  }

  function marketWord(market: string | null, why: string | null): string {
    return market === 'KR' || market === 'US' ? MARKET_WORD[market] : (market ?? `시장 — ${reasonText(why)}`);
  }

  function sideName(row: { name: string | null; symbol: string | null; instrument_id: string | null }): string {
    return row.name ?? row.symbol ?? row.instrument_id ?? `종목 — ${NO_REASON}`;
  }
</script>

{#snippet runnerState(r: RunnerAccount)}
  {#if r.status === 'REPORTED'}<Term domain="runnerPaperState" code={r.state} />{#if r.reason_code} · <Term domain="runnerPaperReason" code={r.reason_code} />{/if}{:else}<Term domain="runnerReport" code={r.status} />{/if}{#if !r.declared} · 배포 설정에 선언 없음{/if}{#if r.blank_reason} — {r.blank_reason}{/if}
{/snippet}

<div class="paper">
  {#if !loaded}
    <SkLines lines={6} />
  {:else}
    <!-- 요약(맨 위): 대회 수익률 · 수상 조건 4개 -->
    <div class="summary">
      {#if paper.length === 0}
        {#if paperAll.length > 0}
          <!-- 다른 시장에는 모의 계좌가 있다 — 이 시장이 비는 까닭은 서버 계좌 목록 그대로(계좌 등록은 운영 승인 사항). -->
          <p class="lead">{MARKET_WORD[market]} 모의투자 계좌 없음</p>
          <p class="dim">
            {#if lists[market]?.accounts}서버 {MARKET_WORD[market]} 계좌 목록 {lists[market]?.accounts?.length ?? 0}개 중 KIS 모의투자 계좌 없음{:else if listErrors[market]}{MARKET_WORD[market]} 계좌 목록 조회 실패 · {errorText(listErrors[market]!)}{:else}{MARKET_WORD[market]} 계좌 목록을 서버가 싣지 않음{/if}
            · 다른 시장 모의 계좌 {otherMarket.map((a) => `${MARKET_WORD[a.market]} ${a.account_id}`).join(', ')}
          </p>
        {:else if rm}
          <p class="lead"><Term domain="paperDeclaration" code={rm.status} /></p>
          {#if rm.blank_reason}<p class="dim">{rm.blank_reason}</p>{/if}
        {:else if runnerError}
          <p class="lead">모의 계좌 상태 조회 실패</p>
          <p class="dim">{errorText(runnerError)}</p>
        {/if}
      {:else if pm?.contest}
        {@const c = pm.contest}
        {@const r = c.return}
        <ContractGap field="대회 순위 · 참가자 수 · 순위 집계 시각" reason="ui.runtime_paper.v1 contest 에 순위 칸 없음(KIS 대회 순위 원천 미수집) — 시안 모의투자 머리" compact />
        <div class="headline">
          <span class="k">대회 수익률</span>
          {#if r.return_pct !== null}
            <span class="big tnum dir-{decimalDirection(r.return_pct)}" use:tip={r.formula}>{signedText(r.return_pct)}%</span>
            <span class="dim">
              {#if r.total_eval !== null}총평가 {moneyText(r.total_eval, pm.currency)} · {/if}예수금 {stamp(r.deposit.at)} · 보유 평가 {stamp(r.holdings_value.at)}{#if r.status !== 'LIVE'} · <Term domain="conditionStatus" code={r.status} />{/if}
            </span>
          {:else}
            <span class="big dim">—</span>
            <span class="dim">{reasonText(r.blank_reason)}</span>
          {/if}
        </div>
        <ul class="conds">
          {#each CONDITION_ROWS as row (row.key)}
            {@const cond = c[row.key]}
            {@const t = conditionText(cond, row.unit, pm.currency)}
            <li>
              <span class="ck" use:tip={[cond.definition, cond.definition_uncertain].filter(Boolean).join(' · ')}>{row.label}{#if cond.definition_uncertain}<sup class="u">[U]</sup>{/if}</span>
              {#if t.value !== null}
                <span class="cv tnum">{t.value} <span class="dim">/ {t.target}</span></span>
                <span class="bar" aria-hidden="true"><span class="fill" class:met={cond.met === true} style:width={barWidth(cond)}></span></span>
                <span class="cs tnum">{cond.met ? '충족' : shareText(cond.progress_bp)}{#if cond.status !== 'READY'} · <Term domain="conditionStatus" code={cond.status} />{/if}</span>
              {:else}
                <span class="cv dim">— <span>/ {t.target}</span></span>
                <span class="bar" aria-hidden="true"></span>
                <span class="cs dim"><Term domain="conditionStatus" code={cond.status} /></span>
              {/if}
              {#if cond.blank_reason}<span class="why dim">{cond.blank_reason}</span>{/if}
            </li>
          {/each}
        </ul>
        <p class="dim">
          {c.window.first_day} ~ {c.window.last_day} 체결 기준 · 기간 안 체결 {c.fills_in_window}건{#if c.fills_outside_window > 0} · 기간 밖 {c.fills_outside_window}건 제외{/if}{#if c.trade_amount.buy !== null} · 매수 {moneyText(c.trade_amount.buy, pm.currency)}{/if}{#if c.trade_amount.sell !== null} · 매도 {moneyText(c.trade_amount.sell, pm.currency)}{/if}{#if c.symbols.list} · 종목 목록 {c.symbols.list.size}개{c.symbols.list.base_date ? `(${c.symbols.list.base_date} 기준 — 규정 고정일)` : ''}{/if}{#if c.symbols.outside_list.length} · 목록 밖 종목 {c.symbols.outside_list.join(', ')}{/if}{#if c.symbols.unresolved.length} · 종목 기호로 풀지 못한 체결 종목 {c.symbols.unresolved.join(', ')}{/if}
        </p>
      {:else}
        <p class="lead">
          KIS 모의투자 계좌 {paper.length}개{#if selected} · {MARKET_WORD[selected.market]} {selected.account_id}{/if}
        </p>
        {#if pm}<p class="dim">대회 조건 — {reasonText(pm.contest_blank_reason)}</p>{/if}
      {/if}
      {#if selected && rm}
        <p class="dim">러너 — {#if selectedRunner}{@render runnerState(selectedRunner)}{:else}러너 기록 · 배포 선언 모두에 이 계좌 없음{/if}</p>
      {/if}
      {#each unlisted as r (`${r.market ?? ''}|${r.account_id}`)}
        <p class="dim">러너 기록 · 선언 모의 계좌 {marketWord(r.market, r.blank_reason)} {r.account_id} — {@render runnerState(r)}</p>
      {/each}
      {#if paperError && !pm}
        <p class="dim">모의 계좌 모델 조회 실패 · {errorText(paperError)}</p>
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
        <p class="dim">장부 조회 실패 · {errorText(bookError)} <button type="button" class="link" onclick={() => selected && loadAccount(selected)}>다시</button></p>
      {:else if !shown}
        <SkLines lines={6} />
      {:else}
        {@const d = shown.env.data}
        {@const src = sourceLine(d.runtime_source)}
        {@const ctl = controlLine(d.control, d.account_blank_reason)}
        {@const rest = d.gaps.filter((g) => !isBrokerField(g.field))}
        <p class="source tone-{src.tone}" use:tip={src.tip}><span class="dot" aria-hidden="true"></span>{MARKET_WORD[d.market]} 러너 원천 · {src.text}{bookLoading ? ' · 다시 받는 중' : ''}</p>

        <div class="pgrid">
        <div class="g6"><Section dense id="paper-venue" title="모의 venue 상태 · 현금" meta={{ tone: ctl.tone, text: ctl.text, tip: ctl.tip }}>
          <p class="sub">
            계좌 {selected.account_id} · {venueWord(selected.venue_kind)}{#if selected.execution_mode} · 실행 모드 <Term domain="execMode" code={selected.execution_mode} />{/if}{#if modeSourceWord(selected.execution_mode_source)} (근거 {modeSourceWord(selected.execution_mode_source)}){/if}
          </p>
          {#if pm}
            {@const v = pm.venue}
            <p class="kv">
              <span class="k">venue</span>
              {#if v.status === 'REPORTED'}
                <Term domain="venueState" code={v.state} />{#if v.reason_code} · <Term domain="paperReason" code={v.reason_code} />{/if}
                {#if v.state === 'ENABLED'} · 주문 {v.order_capability === null ? reasonText(v.blank_reason) : v.order_capability ? '가능' : '불가'} · 신규 진입 {v.new_risk_ready === null ? reasonText(v.blank_reason) : v.new_risk_ready ? '준비됨' : '보류'} · 체결통보 {v.notices_connected === null ? reasonText(v.blank_reason) : v.notices_connected ? '연결' : '끊김'}{#if v.account_truth} · 계좌 진실 <Term domain="dataQuality" code={v.account_truth} />{/if}{/if}
              {:else}
                <Term domain="venueReport" code={v.status} />
              {/if}
              {#if v.file}
                <span class="dim"> · 기록 {stamp(v.file.produced_at)} · <Term domain="fileFreshness" code={v.file.freshness} /></span>
              {/if}
            </p>
            {#if v.blank_reason}<p class="dim">{v.blank_reason}</p>{/if}
            {#if v.degraded && v.degraded.length}
              <ul class="rows dim">{#each v.degraded as why, i (i)}<li>{why}</li>{/each}</ul>
            {/if}
            {#if pm.broker_cash}
              {@const b = pm.broker_cash}
              <dl class="readout">
                <div><dt>주문가능현금(브로커)</dt><dd class="tnum">{b.orderable_cash !== null ? moneyText(b.orderable_cash, b.currency) : '—'}</dd></div>
                <div><dt>예수금(브로커)</dt><dd class="tnum">{b.deposit !== null ? moneyText(b.deposit, b.currency) : '—'}</dd></div>
              </dl>
              <p class="dim">
                브로커 조회 {stamp(b.as_of)} · {b.source_tr ?? `TR — ${reasonText(b.blank_reason)}`} · <Term domain="dataQuality" code={b.quality} />{#if b.blank_reason} · {b.blank_reason}{/if}
              </p>
            {:else}
              <p class="dim">브로커 현금 — {reasonText(pm.broker_cash_blank_reason)}</p>
            {/if}
          {:else if paperError}
            <p class="dim">모의 계좌 모델 조회 실패 · {errorText(paperError)}</p>
          {/if}
          {#if d.account}
            {@const a = d.account}
            <h3>러너 장부 현금</h3>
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
            <p class="dim">{reasonText(d.account_blank_reason)}</p>
          {/if}
        </Section></div>

        <div class="g6"><Section dense id="paper-runner" title="러너 편입 · 장부 개설">
          {#if rm === null}
            <p class="dim">{runnerError ? `러너 모의 계좌 모델 조회 실패 · ${errorText(runnerError)}` : '러너 모의 계좌 모델 받는 중'}</p>
          {:else if selectedRunner === null}
            <p class="dim">러너 기록 · 배포 선언 모두에 이 계좌 없음</p>
          {:else}
            {@const r = selectedRunner}
            <p class="kv">
              <span class="k">러너</span>
              {@render runnerState(r)}{#if r.execution_mode} · 실행 모드 <Term domain="execMode" code={r.execution_mode} />{/if}
              {#if r.file}<span class="dim"> · 기록 {stamp(r.file.produced_at)} · <Term domain="fileFreshness" code={r.file.freshness} /></span>{/if}
            </p>
            {#if r.detail}<p class="dim">{r.detail}</p>{/if}
            {#if r.file?.freshness_reason && r.file.freshness_reason !== r.blank_reason}<p class="dim">{r.file.freshness_reason}</p>{/if}
            {#if r.opening}
              {@const o = r.opening}
              <dl class="readout">
                <div><dt>개설 현금(브로커 예수금)</dt><dd class="tnum">{o.opening_cash === null ? '—' : pm ? moneyText(o.opening_cash, pm.currency) : decimalText(o.opening_cash)}</dd></div>
              </dl>
              <p class="dim">
                잔고 조회 {o.deposit_source_tr ?? `TR — ${reasonText(r.blank_reason)}`} {stamp(o.deposit_as_of)} · 현금 조회 {o.cash_source_tr ?? `TR — ${reasonText(r.blank_reason)}`} {stamp(o.cash_as_of)} · 장부 개설 {stamp(o.opened_at)}{#if o.held_instruments !== null} · 개설 때 보유 {o.held_instruments}종목{/if}
              </p>
            {:else if r.status === 'REPORTED'}
              <p class="dim">장부 개설 기록 없음</p>
            {/if}
            <p class="dim">대회 목록 — {r.tradable_instruments !== null ? `배포 종목 중 ${r.tradable_instruments}종목` : reasonText(r.tradable_not_ready ?? r.blank_reason)}</p>
          {/if}
        </Section></div>

        <div class="g7"><Section dense id="paper-book" title="보유 · 주문 · 체결">
          <ShadowBook {d} />
        </Section></div>

        {#if pm}
          <div class="g5"><Section dense id="paper-unknown" title="확인 필요 주문 · 대사 불일치">
            <h3 class="first">확인 필요 주문</h3>
            {#if pm.unknown_orders === null}
              <p class="dim">{reasonText(pm.unknown_orders_blank_reason)}</p>
            {:else if pm.unknown_orders.length === 0}
              <p class="dim">없음</p>
            {:else}
              <ul class="rows">
                {#each pm.unknown_orders as u, i (i)}
                  <li>
                    <Term domain="unknownSource" code={u.source} /> · {sideName(u)}{#if u.side} · <Term domain="side" code={u.side} />{/if}{#if u.qty} {decimalText(u.qty)}{/if}{#if u.msg_cd} · 응답 {u.msg_cd}{/if} · {stamp(u.at)}
                    {#if u.order_id || u.intent_id}<span class="mono dim"> {u.order_id ?? u.intent_id}</span>{/if}
                    {#if u.detail}<span class="dim"> — {u.detail}</span>{/if}
                  </li>
                {/each}
              </ul>
            {/if}
            <h3>러너 장부 · 브로커 불일치</h3>
            {#if pm.reconcile_divergence === null}
              <p class="dim">{reasonText(pm.reconcile_divergence_blank_reason)}</p>
            {:else if pm.reconcile_divergence.length === 0}
              <p class="dim">미해결 불일치 없음</p>
            {:else}
              <ul class="rows">
                {#each pm.reconcile_divergence as r (r.reconcile_id)}
                  <li use:tip={`기대 ${JSON.stringify(r.expected)} · 관측 ${JSON.stringify(r.observed)}`}>
                    <Term domain="reconcileState" code={r.state} /> · {sideName(r)} · {stamp(r.opened_at)}<span class="dim"> — {r.detail}</span>
                  </li>
                {/each}
              </ul>
            {/if}
          </Section></div>
        {/if}

        <div class="g12"><Section dense id="paper-compare" title="Shadow 대비">
          {#if cmp === null}
            <p class="dim">{compareError ? `비교 모델 조회 실패 · ${errorText(compareError)}` : '비교 모델 받는 중'}</p>
          {:else if cmp.shadow === null}
            <p class="dim">{reasonText(cmp.shadow_blank_reason)}</p>
          {:else}
            {@const s = cmp.shadow}
            {@const p = cmp.paper}
            <div class="tbl-wrap">
              <table class="tbl">
                <thead><tr><th></th><th class="num">Shadow {s.account_id}</th><th class="num">모의 {p.account_id}</th><th class="num">{cmp.definition.diff}</th></tr></thead>
                <tbody>
                  <tr use:tip={cmp.definition.nav}>
                    <td>평가 NAV</td>
                    <td class="num tnum">{s.nav.value !== null ? moneyText(s.nav.value, s.currency) : '—'}<span class="at">{s.nav.value !== null ? stamp(s.nav.published_at) : (s.nav.blank_reason ?? '')}</span></td>
                    <td class="num tnum">{p.nav.value !== null ? moneyText(p.nav.value, p.currency) : '—'}<span class="at">{p.nav.value !== null ? stamp(p.nav.published_at) : (p.nav.blank_reason ?? '')}</span></td>
                    <td class="num tnum">{signedText(cmp.nav_diff?.value ?? null, p.currency) ?? '—'}{#if cmp.nav_diff?.blank_reason}<span class="at">{cmp.nav_diff.blank_reason}</span>{/if}</td>
                  </tr>
                  <tr>
                    <td>장부 현금</td>
                    <td class="num tnum">{moneyText(s.cash.value, s.currency)}<span class="at">{s.cash.as_of ? stamp(s.cash.as_of) : (s.cash.blank_reason ?? '')}</span></td>
                    <td class="num tnum">{moneyText(p.cash.value, p.currency)}<span class="at">{p.cash.as_of ? stamp(p.cash.as_of) : (p.cash.blank_reason ?? '')}</span></td>
                    <td class="num tnum">{signedText(cmp.cash_diff?.value ?? null, p.currency) ?? '—'}</td>
                  </tr>
                  <tr>
                    <td>시작 자본</td>
                    <td class="num tnum">{moneyText(s.opening, s.currency)}</td>
                    <td class="num tnum">{moneyText(p.opening, p.currency)}</td>
                    <td></td>
                  </tr>
                  <tr>
                    <td>보유 종목</td>
                    <td class="num tnum">{s.holdings_count}종목</td>
                    <td class="num tnum">{p.holdings_count}종목</td>
                    <td></td>
                  </tr>
                  <tr>
                    <td>오늘 체결{#if cmp.today} <span class="dim">{cmp.today}</span>{/if}</td>
                    <td class="num tnum">{s.fills_today.fills ?? '—'}건</td>
                    <td class="num tnum">{p.fills_today.fills ?? '—'}건</td>
                    <td class="num tnum">{signedText(cmp.fills_today_diff?.value ?? null) ?? '—'}</td>
                  </tr>
                </tbody>
              </table>
            </div>

            <h3>보유 수량</h3>
            {#if cmp.holdings === null || cmp.holdings.length === 0}
              <p class="dim">양쪽 모두 보유 없음</p>
            {:else}
              <div class="tbl-wrap">
                <table class="tbl">
                  <thead><tr><th>종목</th><th class="num">Shadow</th><th class="num">모의</th><th class="num">차이</th><th>어느 쪽</th></tr></thead>
                  <tbody>
                    {#each cmp.holdings as h (h.instrument_id)}
                      <tr>
                        <td>{sideName(h)}</td>
                        <td class="num tnum">{h.shadow_qty !== null ? decimalText(h.shadow_qty) : '—'}</td>
                        <td class="num tnum">{h.paper_qty !== null ? decimalText(h.paper_qty) : '—'}</td>
                        <td class="num tnum">{signedText(h.qty_diff) ?? '—'}</td>
                        <td><Term domain="presence" code={h.presence} /></td>
                      </tr>
                    {/each}
                  </tbody>
                </table>
              </div>
            {/if}

            <h3>같은 셋업 진입 체결가</h3>
            {#if cmp.entries === null || cmp.entries.length === 0}
              <p class="dim">{cmp.entries === null ? reasonText(cmp.entries_blank_reason) : (cmp.entries_blank_reason ?? '같은 셋업 진입 체결 없음')}</p>
            {:else}
              <div class="tbl-wrap">
                <table class="tbl" use:tip={cmp.definition.entries}>
                  <thead><tr><th>종목 · 셋업</th><th class="num">Shadow 평균가</th><th class="num">모의 평균가</th><th class="num">차이</th></tr></thead>
                  <tbody>
                    {#each cmp.entries as e (`${e.scenario_id}|${e.instrument_id}`)}
                      <tr>
                        <td>{sideName(e)} <span class="mono dim">{e.scenario_id}</span></td>
                        <td class="num tnum">{e.shadow.vwap !== null ? decimalText(e.shadow.vwap) : '—'}<span class="at">{decimalText(e.shadow.qty)}주 · {e.shadow.fills}건</span></td>
                        <td class="num tnum">{e.paper.vwap !== null ? decimalText(e.paper.vwap) : '—'}<span class="at">{decimalText(e.paper.qty)}주 · {e.paper.fills}건</span></td>
                        <td class="num tnum">{signedText(e.price_diff) ?? '—'}{#if e.price_diff_bp !== null}<span class="at">{shareText(e.price_diff_bp)}</span>{/if}</td>
                      </tr>
                    {/each}
                  </tbody>
                </table>
              </div>
              {#if cmp.entries_blank_reason}<p class="dim">{cmp.entries_blank_reason}</p>{/if}
            {/if}
          {/if}
        </Section></div>
        </div>

        {#if rest.length || pm?.gaps.length || rm?.gaps.length}
          <div class="gaps">
            {#each rest as g (g.field)}<ContractGap field={gapLabel(g.field)} reason={g.reason} compact />{/each}
            {#each pm?.gaps ?? [] as g (g.field)}<ContractGap field={gapLabel(g.field)} reason={g.reason} compact />{/each}
            {#each rm?.gaps ?? [] as g (g.field)}<ContractGap field={gapLabel(g.field)} reason={g.reason} compact />{/each}
          </div>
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
    gap: 6px;
  }

  .lead {
    margin: 0;
    font-size: var(--fs-16);
    font-weight: 600;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .headline {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 12px;
  }

  .headline .k {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .big {
    font-size: var(--fs-24);
    font-weight: 600;
    color: var(--ink);
  }

  .conds {
    display: grid;
    gap: 6px;
    margin: 4px 0 0;
    padding: 0;
    list-style: none;
  }

  .conds li {
    display: grid;
    grid-template-columns: minmax(9em, auto) minmax(10em, auto) minmax(6em, 1fr) auto;
    align-items: baseline;
    gap: 4px 12px;
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .conds .why {
    grid-column: 1 / -1;
  }

  .ck {
    color: var(--ink3);
  }

  .u {
    margin-left: 2px;
    font-size: 0.75em;
    color: var(--ink3);
  }

  .cv {
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .bar {
    position: relative;
    height: 2px;
    background: var(--line);
    align-self: center;
  }

  .fill {
    position: absolute;
    inset: 0 auto 0 0;
    background: var(--ink3);
  }

  .fill.met {
    background: var(--ink);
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

  h3 {
    margin: 18px 0 8px;
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
  }

  h3.first {
    margin-top: 0;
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
    margin: 8px 0 4px;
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
    margin: 0 0 4px;
    font-size: var(--fs-14);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .kv .k {
    margin-right: 6px;
    color: var(--ink3);
  }

  .rows {
    display: grid;
    gap: 4px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-14);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .mono {
    font-family: var(--f-mono);
    font-size: 0.92em;
  }

  .tbl-wrap {
    overflow-x: auto;
  }

  .tbl {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-14);
  }

  .tbl th {
    padding: 0 8px 8px 0;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    text-align: left;
    white-space: nowrap;
  }

  .tbl td {
    padding: 8px 8px 8px 0;
    border-top: 1px solid var(--line);
    vertical-align: top;
    overflow-wrap: anywhere;
  }

  .tbl .num {
    text-align: right;
  }

  .at {
    display: block;
    font-size: var(--fs-12);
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

  .pgrid {
    display: grid;
    grid-template-columns: repeat(12, minmax(0, 1fr));
    gap: 18px 28px;
  }

  .pgrid > div {
    min-width: 0;
  }

  .g5 {
    grid-column: span 5;
  }

  .g6 {
    grid-column: span 6;
  }

  .g7 {
    grid-column: span 7;
  }

  .g12 {
    grid-column: 1 / -1;
  }

  /* 확인 필요 구획이 없으면(모의 계좌 모델 없음) 장부가 전폭. */
  .g7:has(+ .g12) {
    grid-column: 1 / -1;
  }

  @media (max-width: 1100px) {
    .pgrid > div {
      grid-column: 1 / -1;
    }
  }
</style>
