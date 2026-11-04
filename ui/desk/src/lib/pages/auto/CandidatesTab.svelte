<script lang="ts">
  /**
   * 자동매매 › 후보(DESK-1101 §5-4 → 11-03 L-1 · L-5 정민님 "후보 / 워치리스트"): 맨 위 한 줄(후보 N · 워치리스트 M · AI 분석 시각 · 시장 판독 요지)
   * → 두 탭(후보 = 자동매매 대상 중 진입가 1.5 ATR 안 · 워치리스트 = 자동매매 대상, 서버 `list`) — 고른 목록만 보인다 →
   * 표(종목 · AI 판정 · 종목 등급 · 셋업 등급 · 진입까지(ATR) · 진입가 · 현재가 · 상태) + 쪽 나눔. AI 판정은 탭이 아니라 열(진입가에서 먼 최종 후보는 워치리스트).
   * 자동매매 대상 밖(옛 관찰)은 이 화면에 없다. PC = 표 + 오른쪽 상세 패널([종목분석]), 폰 = 같은 탭 + 행 → 아래 시트.
   * 원천 = 후보 장부 `ui.ai_selection.v1`(판 MarketDesk 가 요청 때 · 1분 박자로 읽어 `feed` 로 넘김 — 진행 단계 머리와 같은 답, DESK-1101-RUN P1-2): 종목 한 행(셋업 여럿은 행 안), 상태 = 장부의 단계,
   * AI 판정 칸 아래 = AI 한 줄, 없으면 서버의 이유 한 줄 · 셋업 등급 칸 아래 = 셋업 이름.
   * 목록 · 순서(AI 최종 → 규칙 진입 → 카드 점수) · 판정 · ATR 거리는 서버 값 그대로(화면은 고르고 나눌 뿐) — 브리핑 오늘 후보 · 종목 화면과 같은 행(`candidateLedger.ts`).
   * 고른 탭은 주소 `?g=`(cand · watch — 옛 final · rule · reject · observe 는 후보로)에 남긴다(히스토리를 늘리지 않음).
   */
  import type { AiRow } from '../../data/aiSelection';
  import type { RuntimeMarket } from '../../data/runtime';
  import type { AiSelectionFeed } from './aiSelectionFeed.svelte';
  import { now } from '../../now.svelte';
  import Sheet from '../../shell/Sheet.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import CandidateDetail from './CandidateDetail.svelte';
  import { emptyReason, feedLine } from './pipeline';
  import { LIST_TABS, PAGE_SIZE, atrDistanceText, distanceText, firstList, listCount, nameOf, pageOf, priceText, rowsOf, setupGradeText, setupText, stateCell, stockGradeText, tabOf, topLine, verdictCell, type ListTab } from './candidates';

  /** `feed` = 판(MarketDesk)이 읽는 후보 장부 한 벌 — 진행 단계 머리와 같은 답(처음 · 분마다 읽기는 판이 한다). */
  let { market, feed }: { market: RuntimeMarket; feed: AiSelectionFeed } = $props();

  const data = $derived(feed.data);
  const error = $derived(feed.error);
  const generated = $derived(feed.generated);
  const load = () => feed.load();

  // ── 목록 · 쪽 · 고른 행 ──
  const fromUrl = (): ListTab | null => (typeof location === 'undefined' ? null : tabOf(new URLSearchParams(location.search).get('g')));
  let chosen = $state<ListTab | null>(fromUrl());
  // ATR 장부를 만드는 동안은 후보 수가 아직 0 으로 오므로 첫 탭을 그 수로 고르지 않는다(5초 뒤 탭이 뒤집히지 않게, O-23).
  const tab = $derived<ListTab>(chosen ?? (data && data.atr_book?.status !== 'BUILDING' ? firstList(data.counts) : 'CAND'));
  let page = $state(0);
  let selected = $state<string | null>(null);
  let sheetOpen = $state(false);

  function pick(t: ListTab) {
    chosen = t;
    page = 0;
    selected = null;
    const params = new URLSearchParams(location.search);
    params.set('g', t.toLowerCase());
    history.replaceState(history.state, '', `${location.pathname}?${params}`);
  }

  const rows = $derived(data ? rowsOf(data.rows, tab) : []);
  const shown = $derived(pageOf(rows, page));
  // PC 는 오른쪽 패널이 늘 한 종목을 보인다 — 고른 행이 이 쪽에 없으면 쪽의 첫 행.
  const current = $derived.by<AiRow | null>(() => {
    const hit = selected ? rows.find((r) => r.key === selected) : undefined;
    if (hit) return hit;
    return viewport.narrow ? null : (shown.items[0] ?? null);
  });

  function open(r: AiRow) {
    selected = r.key;
    if (viewport.narrow) sheetOpen = true;
  }

  const top = $derived(data ? topLine(data, now.minute) : null);
  /** ATR 장부를 만드는 중(O-23) — 후보(1.5 ATR 안) 수를 아직 셀 수 없다(0 이 아니라 "ATR 계산 중"). */
  const building = $derived(data?.atr_book?.status === 'BUILDING');
  /** 첫 읽기를 기다리는 동안의 한 줄(O-23) — "읽는 중 · n초" · "서버 응답 지연 — n초째 · 자동 재시도". */
  const wait = $derived(feedLine({ pending: feed.pending, waitingSince: feed.waitingSince, error, retryAt: feed.retryAt }, now.ms));
  /** 시장 현지 오늘(YYYY-MM-DD). */
  const today = $derived(new Intl.DateTimeFormat('en-CA', { timeZone: market === 'US' ? 'America/New_York' : 'Asia/Seoul' }).format(new Date(now.minute)));
  const emptyWord: Record<ListTab, string> = {
    CAND: '진입가 1.5 ATR 안 후보 없음',
    WATCH: '워치리스트 없음',
  };
  /** 진입까지 칸의 툴팁 — 거리를 못 잰 까닭(서버 말), 아니면 쓴 ATR 과 그 일봉 날짜. */
  const atrTip = (r: AiRow): string | null =>
    r.entry_distance_atr_milli_blank_reason ?? (r.atr ? `일봉 ATR(14) ${priceText(r.atr)}${r.atr_day ? ` · ${r.atr_day} 일봉까지` : ''}` : null);
</script>

<section class="cand" aria-label="후보">
  {#if !data}
    {#if wait}<p class="blank" class:warn={wait.tone === 'warn'} use:tip={wait.tip}>{wait.text} <button type="button" class="link" onclick={load}>다시 시도</button></p>{/if}
    <SkLines lines={8} />
  {:else}
    {@const d = data}
    <!-- 맨 위 한 줄 — 후보 N · 워치리스트 M · AI 분석 시각 · 시장 판독 요지(서버 문장 그대로) -->
    <p class="top">
      {#if building}<span use:tip={d.atr_book?.why ?? null}>후보 <b>ATR 계산 중</b></span>{:else}<span>후보 <b class="tnum">{top?.candidates ?? 0}</b></span>{/if}
      <span class="sep" aria-hidden="true">·</span>
      <span>워치리스트 <b class="tnum">{top?.watchlist ?? 0}</b></span>
      <span class="sep" aria-hidden="true">·</span>
      <span class="when tnum" class:muted={d.status === 'NONE'}>{top?.run}</span>
      {#if top?.read}
        <span class="sep" aria-hidden="true">·</span>
        <span class="read">{#if top.regime}<b class="regime">{top.regime}</b> — {/if}{top.read}</span>
      {/if}
      {#if error}<span class="stale" use:tip={error.message}>갱신 실패 · 직전 값</span>{/if}
    </p>
    <!-- 세션 넘기기 — 서버 기본 = 시장 현지 날짜의 세션(장이 끝나도 자정까지 오늘 — 11-03 정민님 "오늘 11/3일인데 왜 자꾸 세션이 넘어가버리지").
         지난 세션 AI 판정(11-02 "ai가 판단한 사실들좀 보고싶은데") · 장 마감 뒤 러너가 쓴 다음 세션 준비는 링크로. -->
    {#if feed.session !== null}
      <p class="sess">
        <span>{feed.session.slice(5).replace('-', '.')} 세션 판정</span>
        <button type="button" class="link" onclick={() => feed.show(null)}>지금 세션으로</button>
      </p>
    {:else if d.previous_session || d.next_session}
      {@const prev = d.previous_session}
      {@const next = d.next_session}
      <p class="sess">
        {#if prev}<button type="button" class="link" onclick={() => feed.show(prev)}>지난 세션 {prev.slice(5).replace('-', '.')} AI 판정 보기</button>{/if}
        {#if prev && next}<span class="sep" aria-hidden="true">·</span>{/if}
        {#if next}<button type="button" class="link" onclick={() => feed.show(next)}>다음 세션 {next.slice(5).replace('-', '.')} 준비 보기</button>{/if}
      </p>
    {/if}
    {#if d.session === null}
      <p class="blank">후보가 있는 세션 없음{d.blank_reason ? ` — ${d.blank_reason}` : ''}</p>
    {:else}
      <div class="split" class:phone={viewport.narrow || current === null}>
        <div class="list">
          <div class="gtabs" role="tablist" aria-label="후보 목록">
            {#each LIST_TABS as t (t.id)}
              <button type="button" role="tab" class="gt" aria-selected={tab === t.id} class:on={tab === t.id} onclick={() => pick(t.id)}>
                {t.label}<span class="n tnum">{t.id === 'CAND' && building ? '…' : listCount(d.counts, t.id).toLocaleString('ko-KR')}</span>
              </button>
            {/each}
            {#if !viewport.narrow}<span class="sp">{d.session.slice(5).replace('-', '.')} 세션 · AI 최종 → 규칙 진입 → 카드 점수 순</span>{/if}
          </div>

          {#if rows.length === 0}
            <p class="blank">{emptyReason(d, tab, today, now.minute) ?? emptyWord[tab]}</p>
          {:else if viewport.narrow}
            <ul class="plist" aria-label="{LIST_TABS.find((t) => t.id === tab)?.label} {rows.length}종목">
              {#each shown.items as r (r.key)}
                {@const v = verdictCell(r)}
                <li>
                  <PhoneRow
                    title={nameOf(r)}
                    aside={r.symbol ?? r.instrument_id}
                    line="AI {v.text} · 종목 {stockGradeText(r)} · 셋업 {setupGradeText(r)}"
                    lineTone={v.tone === 'final' ? 'accent' : 'plain'}
                    value={atrDistanceText(r.entry_distance_atr_milli) ?? '—'}
                    note={distanceText(r.entry_distance_bp)}
                    label="{nameOf(r)} 후보 자세히"
                    onopen={() => open(r)}
                  />
                </li>
              {/each}
            </ul>
          {:else}
            <div class="scroll">
              <table>
                <thead>
                  <tr>
                    <th scope="col" class="c-name">종목</th>
                    <th scope="col" class="c-grade">AI 판정</th>
                    <th scope="col">종목 등급</th>
                    <th scope="col">셋업 등급</th>
                    <th scope="col" class="num">진입까지</th>
                    <th scope="col" class="num">진입가</th>
                    <th scope="col" class="num">현재가</th>
                    <th scope="col">상태</th>
                  </tr>
                </thead>
                <tbody>
                  {#each shown.items as r (r.key)}
                    {@const v = verdictCell(r)}
                    {@const st = stateCell(r)}
                    <!-- 행 어디를 눌러도 상세 — 키보드는 이름 단추로 같은 일을 한다. -->
                    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
                    <tr class:sel={current?.key === r.key} onclick={() => open(r)}>
                      <td class="c-name">
                        <button type="button" class="nm" aria-pressed={current?.key === r.key} onclick={(e) => { e.stopPropagation(); open(r); }} title={nameOf(r)}>{nameOf(r)}</button>
                        <small class="mono">{r.symbol ?? r.instrument_id}</small>
                      </td>
                      <td class="c-grade">
                        <span class="g {v.tone}" use:tip={v.tip}><i class="dot" aria-hidden="true"></i>{v.text}</span>
                        <span class="one">{r.ai?.one_line ?? r.reason_line}</span>
                      </td>
                      <td use:tip={r.stock_grade_blank_reason}>{stockGradeText(r)}</td>
                      <td class="tnum">{setupGradeText(r)}<small class="sn">{setupText(r)}</small></td>
                      <td class="num tnum" use:tip={atrTip(r)}>
                        {atrDistanceText(r.entry_distance_atr_milli) ?? '—'}
                        {#if distanceText(r.entry_distance_bp)}<small class="dist">{distanceText(r.entry_distance_bp)}</small>{/if}
                      </td>
                      <td class="num tnum" use:tip={r.entry_blank_reason}>{priceText(r.entry) ?? '—'}</td>
                      <td class="num tnum" use:tip={r.current?.blank_reason ?? null}>
                        <span class:stale={r.current?.stale === true}>{priceText(r.current?.price ?? null) ?? '—'}</span>
                      </td>
                      <td class="st" class:hot={st.hot} use:tip={st.tip}>{st.text}</td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
          {/if}

          {#if shown.pages > 1}
            <nav class="pager" aria-label="쪽">
              <span class="tnum">{shown.page * PAGE_SIZE + 1}–{Math.min(rows.length, (shown.page + 1) * PAGE_SIZE)} / {rows.length.toLocaleString('ko-KR')}</span>
              <span class="pg">
                <button type="button" disabled={shown.page === 0} onclick={() => (page = shown.page - 1)} aria-label="앞 쪽">‹</button>
                <span class="tnum">{shown.page + 1} / {shown.pages}</span>
                <button type="button" disabled={shown.page >= shown.pages - 1} onclick={() => (page = shown.page + 1)} aria-label="다음 쪽">›</button>
              </span>
            </nav>
          {/if}
        </div>

        {#if !viewport.narrow && current}
          <aside class="panel" aria-label="{nameOf(current)} 상세">
            <CandidateDetail {market} row={current} session={d.session} trigger={generated} />
          </aside>
        {/if}
      </div>
    {/if}
  {/if}
</section>

{#if viewport.narrow}
  <Sheet open={sheetOpen && current !== null} onclose={() => (sheetOpen = false)} label="{current ? nameOf(current) : '후보'} 자세히">
    <div class="psheet">
      {#if current && data}<CandidateDetail {market} row={current} session={data.session} trigger={generated} phone onleave={() => (sheetOpen = false)} />{/if}
    </div>
  </Sheet>
{/if}

<style>
  .cand {
    display: grid;
    gap: 12px;
    min-width: 0;
  }

  .top {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 10px;
    margin: 0;
    font-size: var(--fs-15);
    color: var(--ink2);
    line-height: 1.55;
  }

  .top b {
    font-weight: 600;
    color: var(--ink);
  }

  .top .when {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .top .when.muted {
    color: var(--ink3);
  }

  .top .read {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .top .regime {
    font-weight: 600;
  }

  .sep {
    color: var(--ink3);
  }

  .stale {
    font-size: var(--fs-12);
    color: var(--warn);
  }

  .sess {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .link {
    padding: 0;
    font: inherit;
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 3px;
    background: none;
    border: 0;
    cursor: pointer;
  }

  .link:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  .split {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(360px, 420px);
    gap: 0;
    min-width: 0;
  }

  .split.phone {
    grid-template-columns: minmax(0, 1fr);
  }

  .list {
    display: grid;
    align-content: start;
    gap: 4px;
    min-width: 0;
    padding-right: 16px;
  }

  .split.phone .list {
    padding-right: 0;
  }

  .panel {
    min-width: 0;
    padding: 16px 18px;
    border-left: 1px solid var(--line);
    background: var(--s1);
    border-radius: 0 var(--r-panel) var(--r-panel) 0;
    align-self: start;
    position: sticky;
    top: 8px;
    max-height: calc(100vh - 96px);
    overflow: auto;
  }

  /* 한 줄 묶음 탭 — 박스 없이 글자 위계와 밑줄(최종 후보는 강조 한 색). */
  .gtabs {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px;
    border-bottom: 1px solid var(--line);
  }

  .gt {
    padding: 8px 14px;
    font: inherit;
    font-size: var(--fs-15);
    color: var(--ink2);
    background: none;
    border: 0;
    cursor: pointer;
    transition: color var(--dur-hover) var(--ease);
  }

  .gt .n {
    margin-left: 6px;
    font: 500 var(--fs-13) var(--f-mono);
    color: var(--ink3);
  }

  .gt:hover {
    color: var(--ink);
  }

  .gt.on {
    color: var(--ink);
    box-shadow: inset 0 -2px 0 var(--ink);
  }

  .gt:focus-visible,
  .nm:focus-visible,
  .pager button:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  .sp {
    margin-left: auto;
    padding: 8px 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .scroll {
    overflow-x: auto;
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-14);
  }

  th {
    padding: 6px 8px;
    text-align: left;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    border-bottom: 1px solid var(--line);
    white-space: nowrap;
  }

  td {
    padding: 9px 8px;
    vertical-align: top;
    border-bottom: 1px solid var(--line);
  }

  tbody tr {
    cursor: pointer;
    transition: background var(--dur-hover) var(--ease);
  }

  tbody tr:hover td {
    background: var(--s1);
  }

  tbody tr.sel td {
    background: var(--s2);
  }

  .c-name {
    width: 20%;
    max-width: 0;
  }

  .c-grade {
    width: 24%;
  }

  .sn {
    margin-top: 2px;
    font-family: inherit;
    overflow-wrap: anywhere;
  }

  .nm {
    display: block;
    max-width: 100%;
    padding: 0;
    font: inherit;
    font-weight: 500;
    color: var(--ink);
    text-align: left;
    background: none;
    border: 0;
    cursor: pointer;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .mono,
  small {
    display: block;
    font: var(--fs-12) var(--f-mono);
    color: var(--ink3);
  }

  .g {
    display: inline-flex;
    align-items: baseline;
    gap: 6px;
    white-space: nowrap;
  }

  .dot {
    display: inline-block;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    transform: translateY(-1px);
  }

  .g.final {
    color: var(--pt-ink);
    font-weight: 600;
  }

  .g.final .dot {
    background: var(--pt);
  }

  .g.watch {
    color: var(--ink2);
  }

  .g.watch .dot {
    box-shadow: inset 0 0 0 1.5px var(--ink2);
  }

  .g.reject {
    color: var(--ink3);
  }

  .g.reject .dot {
    background: var(--line2);
  }

  .g.observe {
    color: var(--ink2);
    white-space: normal;
  }

  .g.observe .dot {
    display: none;
  }

  .g.rule {
    color: var(--ink);
    white-space: normal;
  }

  .g.rule .dot {
    background: var(--ink2);
  }

  .one {
    display: block;
    margin-top: 2px;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .st {
    font-size: var(--fs-13);
    color: var(--ink2);
    white-space: nowrap;
  }

  .st.hot {
    color: var(--ink);
    font-weight: 600;
  }

  .num {
    text-align: right;
    font-family: var(--f-mono);
    white-space: nowrap;
  }

  .num .stale {
    color: var(--ink3);
  }

  .dist {
    margin-top: 2px;
  }

  .blank.warn {
    color: var(--warn);
  }

  .blank {
    margin: 0;
    padding: 12px 0;
    font-size: var(--fs-14);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .pager {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding-top: 8px;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .pg {
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }

  .pager button {
    min-width: 32px;
    min-height: 32px;
    font: inherit;
    font-size: var(--fs-16);
    color: var(--ink2);
    background: none;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    cursor: pointer;
  }

  .pager button:disabled {
    color: var(--line2);
    cursor: default;
  }

  .plist {
    display: grid;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .psheet {
    display: grid;
    padding: 0 16px 24px;
  }

  @media (max-width: 1100px) {
    .split {
      grid-template-columns: minmax(0, 1fr);
    }

    .list {
      padding-right: 0;
    }

    .panel {
      position: static;
      max-height: none;
      border-left: 0;
      border-top: 1px solid var(--line);
      border-radius: var(--r-panel);
      margin-top: 12px;
    }
  }

  /* 폰 — 묶음 탭은 한 줄을 똑같이 나눠(누르기 44px), 표 대신 한 종목 한 행 · 행을 누르면 아래 시트. */
  @media (max-width: 760px) {
    .top {
      font-size: var(--fs-14);
    }

    /* 탭 다섯 — 좁으면 한 줄 그대로 옆으로 밀린다(글자가 두 줄로 깨지지 않게). */
    .gtabs {
      flex-wrap: nowrap;
      gap: 0;
      overflow-x: auto;
      scrollbar-width: none;
    }

    .gt {
      flex: 1 1 0;
      min-height: 44px;
      padding: 8px 4px;
      font-size: var(--fs-13);
      text-align: center;
      white-space: nowrap;
    }

    .gt .n {
      margin-left: 4px;
    }

    .pager button {
      min-width: 44px;
      min-height: 44px;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .gt,
    tbody tr {
      transition: none;
    }
  }
</style>
