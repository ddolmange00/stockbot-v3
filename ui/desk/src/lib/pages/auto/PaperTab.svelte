<script lang="ts">
  /**
   * 자동매매 · 모의투자 — 2026-10-04 대표님 "자동매매 페이지 안에 탭 하나 신설해서 모의투자 현황 볼 수 있게".
   * 1단계: 계좌 선택형 조회(§16 `ui.runtime_account.v1` `accounts[]` 에서 서버가 KIS 모의투자로 정한 계좌, 장부는 `?account=`).
   * 2단계(DESK2): 맨 위 = 대회 수익률 · 수상 조건 4개(`ui.runtime_paper.v1` `contest`), 그 아래 모의 venue 상태 · 브로커 현금,
   * 주문 · 체결 기록(LedgerBook — 보유 로트는 위 보유 · 주문 표 한 곳에만), 확인 필요 주문 · 대사 불일치. (Shadow 대비 비교는 Shadow 계좌 퇴역으로 없앴다 — 정민님 2026-10-21.)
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
  import { shareText } from './ledger';
  import {
    CONDITION_ROWS,
    accountKey,
    accountPath,
    conditionText,
    paperAccounts,
    paperAccountsPath,
    paperPath,
    parseAccountList,
    parsePaperAccountsModel,
    parsePaperBook,
    parsePaperModel,
    signedText,
    groupDivergence,
    type AccountSelection,
    type Condition,
    type PaperAccountsEnvelope,
    type PaperBook,
    type PaperEnvelope,
    type VenueAccount,
  } from './paper';
  import Section from './Section.svelte';
  import LedgerBook from './LedgerBook.svelte';
  import { MARKET_WORD, decimalDirection, decimalText, moneyText } from './view';
  import Segmented from '../../widgets/Segmented.svelte';
  import Sheet from '../../shell/Sheet.svelte';
  import FactList, { type Fact } from '../../widgets/FactList.svelte';
  import PhoneBig from '../../widgets/PhoneBig.svelte';
  import PhoneHead from '../../widgets/PhoneHead.svelte';
  import PhoneProgress from '../../widgets/PhoneProgress.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import { conditionFacts, conditionRow, contestFacts, contestRow, divergenceFacts, divergenceRow, unknownFacts, unknownRow } from './paperPhone';

  let { market }: { market: RuntimeMarket } = $props();

  $effect(() => demandTopics('auto-paper', ['runtimeAccountKr', 'runtimeAccountUs']));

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
  /** 시장 = 자동매매 맨 위 한 곳의 선택(정보구조 v2) — 그 시장의 KIS 모의투자 계좌만. 다른 시장 계좌는 수만 알린다. */
  const paperAll = $derived(paperAccounts(known));
  const paper = $derived(paperAll.filter((a) => a.market === market));
  const otherMarket = $derived(paperAll.filter((a) => a.market !== market));
  const selected = $derived<VenueAccount | null>(paper.find((a) => accountKey(a) === chosen) ?? paper[0] ?? null);
  /** 러너 상태 파일 투영(서버 판정 그대로) · 고른 계좌의 러너 줄 · 계좌 목록에 모의투자로 없는 러너 · 선언 계좌. */
  const rm = $derived(runnerModel?.data ?? null);

  /** 고른 계좌의 두 응답(장부 · 모의 모델)을 함께 다시 읽는다 — 늦게 온 이전 계좌 응답은 버린다. */
  function loadAccount(account: VenueAccount) {
    const mine = ++bookSeq;
    void requestJson(accountPath(account.market, account.account_id), { method: 'GET' }, parsePaperBook).then((got) => {
      if (mine !== bookSeq) return;
      if (got.ok) {
        book = got.value;
        bookError = null;
      } else {
        bookError = got.error;
      }
    });
    void requestJson(paperPath(account.market, account.account_id), { method: 'GET' }, parsePaperModel).then((got) => {
      if (mine !== bookSeq) return;
      if (got.ok) {
        paperModel = got.value;
        paperError = null;
      } else {
        paperError = got.error;
      }
    });
  }

  /** 다시 읽는 계기 = 고른 계좌 · 두 시장 계좌 주제의 새 스냅샷(목록을 다시 받아 객체만 바뀐 것은 계기가 아니다). */
  const selectedKey = $derived(selected ? accountKey(selected) : null);

  $effect(() => {
    void snapshots;
    if (selectedKey === null) {
      book = null;
      paperModel = null;
      return;
    }
    const account = untrack(() => selected);
    if (account) loadAccount(account);
  });

  const mineOf = <T extends { data: { account_id: string | null; market: RuntimeMarket } }>(x: T | null): T | null =>
    x !== null && selected !== null && x.data.account_id === selected.account_id && x.data.market === selected.market ? x : null;

  const shown = $derived(book !== null && selected !== null && book.selection.account_id === selected.account_id && book.env.data.market === selected.market ? book : null);
  const pm = $derived(mineOf(paperModel)?.data ?? null);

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

  function sideName(row: { name: string | null; symbol: string | null; instrument_id: string | null }): string {
    return row.name ?? row.symbol ?? row.instrument_id ?? `종목 — ${NO_REASON}`;
  }

  // ── 폰(정민님 10-26 폰 문법): 대회 수익률 · 수상 조건 · 확인 필요 주문 · 대사 불일치 = 한 항목 한 행, 누르면 시트 하나. 고른 항목은
  //    열쇠로만 들고 시트 글은 지금 모델에서 다시 만든다(새 스냅샷이 와도 낡은 글을 붙들지 않음). 닫는 동안은 열쇠를 남겨 글이 사라지지 않게.
  type PaperSheetKey = { kind: 'contest' } | { kind: 'cond'; i: number } | { kind: 'unknown'; i: number } | { kind: 'div'; key: string };
  let sheetKey = $state<PaperSheetKey | null>(null);
  let sheetOpen = $state(false);
  function openSheet(k: PaperSheetKey) {
    sheetKey = k;
    sheetOpen = true;
  }
  const sheet = $derived.by((): { title: string; value: string | null; tone: 'up' | 'down' | null; facts: Fact[] } | null => {
    const k = sheetKey;
    if (k === null || pm === null) return null;
    if (k.kind === 'contest' || k.kind === 'cond') {
      const c = pm.contest;
      if (!c) return null;
      if (k.kind === 'contest') {
        const r = contestRow(c, pm.currency, stamp);
        return { title: r.title, value: r.value, tone: r.tone, facts: contestFacts(c, pm.currency, stamp) };
      }
      const row = CONDITION_ROWS[k.i];
      if (!row) return null;
      const r = conditionRow(row, c[row.key], pm.currency);
      return { title: r.title, value: r.value, tone: null, facts: conditionFacts(row, c[row.key], pm.currency) };
    }
    if (k.kind === 'unknown') {
      const u = pm.unknown_orders?.[k.i];
      if (!u) return null;
      const r = unknownRow(u, sideName(u), stamp);
      return { title: r.title, value: r.value, tone: null, facts: unknownFacts(u, sideName(u), stamp) };
    }
    const g = pm.reconcile_divergence ? groupDivergence(pm.reconcile_divergence).find((x) => x.key === k.key) : undefined;
    if (!g) return null;
    const names = g.rows.map((x) => sideName(x));
    const r = divergenceRow(g, names, stamp);
    return { title: r.title, value: r.value, tone: null, facts: divergenceFacts(g, names, stamp) };
  });
</script>

<div class="paper">
  {#if !loaded}
    <SkLines lines={6} />
  {:else}
    <!-- 요약(맨 위): 대회 수익률 · 수상 조건 4개 -->
    <div class="summary">
      {#if paper.length === 0}
        {#if paperAll.length > 0}
          <!-- 다른 시장에는 모의 계좌가 있다 — 이 시장이 비는 까닭은 서버 계좌 목록 그대로(계좌 등록은 운영 승인 사항). -->
          <!-- 까닭(서버 계좌 목록 · 조회 오류 · 계좌 id)은 툴팁 — 화면에는 없다는 사실과 어느 시장에 있는지만(정민님 10-26). -->
          <p class="lead" use:tip={lists[market]?.accounts ? `서버 ${MARKET_WORD[market]} 계좌 목록 ${lists[market]?.accounts?.length ?? 0}개 중 KIS 모의투자 계좌 없음` : listErrors[market] ? `계좌 목록 조회 실패 · ${errorText(listErrors[market]!)}` : '계좌 목록을 서버가 싣지 않음'}>{MARKET_WORD[market]} 모의투자 계좌 없음</p>
          <p class="dim">모의투자 계좌는 {[...new Set(otherMarket.map((a) => MARKET_WORD[a.market]))].join(' · ')}에만 있음</p>
        {:else if rm}
          <p class="lead" use:tip={rm.blank_reason}><Term domain="paperDeclaration" code={rm.status} /></p>
        {:else if runnerError}
          <p class="lead" use:tip={errorText(runnerError)}>모의 계좌 상태 조회 실패</p>
        {/if}
      {:else if pm?.contest && viewport.narrow}
        <!-- 폰(10-27 폰 시안): 대회 수익률 = 큰 숫자 하나 + 총평가 · 조회 시각, 수상 조건 넷 = 진행 막대(지금 값 · 진행 · 목표 — 서버 progress_bp).
             기간 · 체결 · 매수 · 매도 · 대상 종목과 조건 기준 문장은 시트. -->
        {@const c = pm.contest}
        {@const cr = contestRow(c, pm.currency, stamp)}
        <div class="ph-rows">
          <PhoneBig label="대회 수익률{cr.aside ? ` · ${cr.aside}` : ''}" value={cr.value} tone={cr.tone} sub={[cr.line, cr.note].filter(Boolean).join(' · ')}>
            <button type="button" class="pill press" onclick={() => openSheet({ kind: 'contest' })}>대회 기간 · 체결 <span aria-hidden="true">›</span></button>
          </PhoneBig>
          <PhoneHead level="group" title="수상 조건" />
          {#each CONDITION_ROWS as row, i (row.key)}
            {@const cond = c[row.key]}
            {@const x = conditionRow(row, cond, pm.currency)}
            <PhoneProgress
              title={x.title}
              value={x.value}
              pct={cond.progress_bp !== null ? cond.progress_bp / 100 : cond.met ? 100 : null}
              done={cond.met === true}
              left={x.line}
              right={x.note}
              onopen={() => openSheet({ kind: 'cond', i })}
            />
          {/each}
        </div>
      {:else if pm?.contest}
        {@const c = pm.contest}
        {@const r = c.return}
        <div class="headline">
          <span class="k">대회 수익률{#if r.base_label} <span class="dim">{r.base_label}</span>{/if}</span>
          {#if r.return_pct !== null}
            <span class="big tnum dir-{decimalDirection(r.return_pct)}" use:tip={r.formula}>{signedText(r.return_pct)}%</span>
            <!-- 총평가의 출처(증권사 조회 TR 이름 등)는 툴팁 — 화면에는 금액과 조회 시각만(정민님 10-26 "코드 글자 제거"). -->
            <span class="dim" use:tip={r.total_eval_input !== null ? `증권사 잔고 총평가${r.total_eval_input.source_tr ? ` · ${r.total_eval_input.source_tr}` : ''}` : '예수금 · 보유 평가 조회 시각'}>
              {#if r.total_eval !== null}총평가 {moneyText(r.total_eval, pm.currency)} · {/if}{#if r.total_eval_input !== null}{stamp(r.total_eval_input.at)} 조회{:else}예수금 {stamp(r.deposit.at)} · 보유 평가 {stamp(r.holdings_value.at)}{/if}{#if r.status !== 'LIVE'} · <Term domain="conditionStatus" code={r.status} />{/if}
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
            <li use:tip={cond.blank_reason}>
              <span class="ck" use:tip={[cond.definition, cond.definition_uncertain].filter(Boolean).join(' · ')}>{row.label}</span>
              {#if t.value !== null}
                <span class="cv tnum">{t.value} <span class="dim">/ {t.target}</span></span>
                <span class="bar" aria-hidden="true"><span class="fill" class:met={cond.met === true} style:width={barWidth(cond)}></span></span>
                <span class="cs tnum">{cond.met ? '충족' : shareText(cond.progress_bp)}{#if cond.status !== 'READY'} · <Term domain="conditionStatus" code={cond.status} />{/if}</span>
              {:else}
                <span class="cv dim">— <span>/ {t.target}</span></span>
                <span class="bar" aria-hidden="true"></span>
                <span class="cs dim"><Term domain="conditionStatus" code={cond.status} /></span>
              {/if}
            </li>
          {/each}
        </ul>
        <!-- 대회 기간 · 체결 · 매수 · 매도 한 줄. 대상 종목 목록(규정 고정일)과 기간 밖 체결은 툴팁. -->
        <p class="dim" use:tip={[c.symbols.list ? `대회 대상 종목 ${c.symbols.list.size}개${c.symbols.list.base_date ? `(${c.symbols.list.base_date} 기준)` : ''}` : null, c.fills_outside_window > 0 ? `기간 밖 체결 ${c.fills_outside_window}건 제외` : null, c.symbols.unresolved.length ? `종목을 확인하지 못한 체결 ${c.symbols.unresolved.join(', ')}` : null].filter(Boolean).join(' · ') || null}>
          대회 기간 {c.window.first_day.slice(5).replace('-', '.')} ~ {c.window.last_day.slice(5).replace('-', '.')} · 체결 {c.fills_in_window}건{#if c.trade_amount.buy !== null} · 매수 {moneyText(c.trade_amount.buy, pm.currency)}{/if}{#if c.trade_amount.sell !== null} · 매도 {moneyText(c.trade_amount.sell, pm.currency)}{/if}{#if c.symbols.outside_list.length} · 대상 밖 종목 {c.symbols.outside_list.length}개{/if}
        </p>
      {/if}
    </div>

    {#if paper.length > 1}
      <!-- 계좌 고르기 = 데스크 공용 세그먼트(선택 표시는 하나 — 정민님 10-25). -->
      <Segmented label="모의투자 계좌" options={paper.map((a) => ({ id: accountKey(a), label: `${MARKET_WORD[a.market]} ${a.account_id}` }))} value={selected ? accountKey(selected) : ''} onchange={(k) => (chosen = k)} />
    {/if}

    {#if selected}
      {#if bookError && !shown}
        <p class="dim"><span use:tip={errorText(bookError)}>주문 · 체결 기록을 받지 못함</span> <button type="button" class="link" onclick={() => selected && loadAccount(selected)}>다시</button></p>
      {:else if !shown}
        <SkLines lines={6} />
      {:else}
        {@const d = shown.env.data}
        <!-- 정민님 10-23 "아예 지워 필요없으니까" — 모의 venue · 브로커 현금 · 러너 편입/장부 개설 구획 삭제. 계좌 상태는 커맨더센터 · 맨 위 운용 배지가 말한다. -->
        <div class="pgrid">
        <div class="g7"><Section dense id="paper-book" title="주문 · 체결 기록">
          <LedgerBook {d} />
        </Section></div>

        {#if paperError && !pm}
          <p class="dim g5" use:tip={errorText(paperError)}>확인 필요 주문 · 불일치를 받지 못함</p>
        {/if}
        {#if pm}
          <div class="g5"><Section dense id="paper-unknown" title="확인 필요 주문 · 대사 불일치">
            <h3 class="first">확인 필요 주문</h3>
            {#if pm.unknown_orders === null}
              <p class="dim">{reasonText(pm.unknown_orders_blank_reason)}</p>
            {:else if pm.unknown_orders.length === 0}
              <p class="dim">없음</p>
            {:else if viewport.narrow}
              <ul class="plist" aria-label="확인 필요 주문">
                {#each pm.unknown_orders as u, i (i)}
                  {@const x = unknownRow(u, sideName(u), stamp)}
                  <li><PhoneRow title={x.title} line={x.line} value={x.value} label="{x.title} 확인 필요 주문 자세히" onopen={() => openSheet({ kind: 'unknown', i })} /></li>
                {/each}
              </ul>
            {:else}
              <ul class="rows">
                {#each pm.unknown_orders as u, i (i)}
                  <li>
                    <!-- 주문 번호 · 증권사 응답 코드 · 서버 설명은 툴팁(화면에는 무엇이 · 언제만). -->
                    <span use:tip={[u.order_id ? `주문 ${u.order_id}` : u.intent_id ? `의도 ${u.intent_id}` : null, u.msg_cd ? `증권사 응답 ${u.msg_cd}` : null, u.detail].filter(Boolean).join(' · ') || null}><Term domain="unknownSource" code={u.source} /> · {sideName(u)}{#if u.side} · <Term domain="side" code={u.side} />{/if}{#if u.qty} {decimalText(u.qty)}주{/if} · {stamp(u.at)}</span>
                  </li>
                {/each}
              </ul>
            {/if}
            <h3>러너 장부 · 브로커 불일치</h3>
            {#if pm.reconcile_divergence === null}
              <p class="dim">{reasonText(pm.reconcile_divergence_blank_reason)}</p>
            {:else if pm.reconcile_divergence.length === 0}
              <p class="dim">미해결 불일치 없음</p>
            {:else if viewport.narrow}
              <ul class="plist" aria-label="러너 장부 · 브로커 불일치">
                {#each groupDivergence(pm.reconcile_divergence) as g (g.key)}
                  {@const x = divergenceRow(g, g.rows.map((r) => sideName(r)), stamp)}
                  <li><PhoneRow title={x.title} line={x.line} value={x.value} note={x.note} label="{x.title} 자세히" onopen={() => openSheet({ kind: 'div', key: g.key })} /></li>
                {/each}
              </ul>
            {:else}
              <ul class="rows">
                {#each groupDivergence(pm.reconcile_divergence) as g (g.key)}
                  <li>
                    <Term domain="reconcileState" code={g.state} /> · <b class="tnum">{g.rows.length}종목</b> · 기대 {g.expected}{#if g.observedQty !== null} · 관측 보유 {g.observedQty}주{/if}{#if g.observedOrders !== null} · 관측 주문 {g.observedOrders}건{/if} · 최근 {stamp(g.latest)}
                    <span class="dim"> — {g.detail}</span>
                    {#if g.rows.length > 1}
                      <details class="names"><summary>종목 {g.rows.length}개</summary><span class="dim">{g.rows.map((r) => sideName(r)).join(' · ')}</span></details>
                    {:else}
                      <span class="dim"> · {sideName(g.rows[0])}</span>
                    {/if}
                  </li>
                {/each}
              </ul>
            {/if}
          </Section></div>
        {/if}

        </div>

      {/if}
    {/if}
  {/if}
  {#if viewport.narrow}
    <Sheet open={sheetOpen && sheet !== null} onclose={() => (sheetOpen = false)} label="{sheet?.title ?? '모의투자'} 자세히">
      {#snippet head()}
        {#if sheet}
          <div class="sh-head">
            <span class="sh-t">{sheet.title}</span>
            {#if sheet.value}<span class="sh-v tnum" class:up={sheet.tone === 'up'} class:down={sheet.tone === 'down'}>{sheet.value}</span>{/if}
          </div>
        {/if}
      {/snippet}
      {#if sheet}
        <div class="psheet">
          <FactList label="{sheet.title} 자세히" facts={sheet.facts} />
        </div>
      {/if}
    </Sheet>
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


  .ck {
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

  .names summary {
    cursor: pointer;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .mono {
    font-family: var(--f-mono);
    font-size: 0.92em;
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

  /* 확인 필요 구획이 없으면(모의 계좌 모델 없음) 장부가 전폭. */
  .g7:last-child {
    grid-column: 1 / -1;
  }

  @media (max-width: 1100px) {
    .pgrid > div {
      grid-column: 1 / -1;
    }
  }

  /* 폰(10-27 폰 시안) — 대회 수익률 = 큰 숫자 + 알약, 수상 조건 = 진행 막대, 나머지 = 한 항목 한 행(PhoneRow) + 시트.
     행 묶음은 한 칸(긴 회색 줄이 값을 화면 밖으로 밀지 않게). */
  @media (max-width: 760px) {
    .ph-rows,
    .plist {
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      min-width: 0;
      margin: 0;
      padding: 0;
      list-style: none;
    }

    .pill {
      display: inline-flex;
      align-items: center;
      gap: 4px;
      padding: 7px 12px;
      border: 0;
      border-radius: 999px;
      background: var(--s2);
      color: var(--ink);
      font: inherit;
      font-size: 14px;
      cursor: pointer;
    }

    .pill span {
      color: var(--ink3);
    }

    .sh-head {
      display: flex;
      align-items: baseline;
      gap: 8px;
      width: 100%;
      min-width: 0;
    }

    .sh-t {
      min-width: 0;
      font-size: 19px;
      font-weight: 600;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .sh-v {
      margin-left: auto;
      font-size: 19px;
      font-weight: 600;
      white-space: nowrap;
    }

    .sh-v.up {
      color: var(--up);
    }

    .sh-v.down {
      color: var(--down);
    }

    .psheet {
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 4px;
      padding: 0 16px 20px;
    }
  }
</style>
