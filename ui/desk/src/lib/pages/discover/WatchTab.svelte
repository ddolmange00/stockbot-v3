<script lang="ts">
  /**
   * 시장 후보 · 관심종목(§5.3 — 목록 ↔ 상세 나란히, 계약 §17 `ui.watchlist.v1`).
   * 왼쪽 목록 = 가상 스크롤(행 높이 고정), 오른쪽 상세 = 시세 · 미니 차트(60일+레벨 — 고른 행 하나만 §19 ui.symbol_quick.v1 을
   * 지연 요청) · 등록 경로 · 뉴스·공시 3 · 봇 좌표(오늘 스캔 순위·등급, 러너 후보) · [종목분석 열기]. 두 시장이 한 응답이고 화면은
   * 거르기만 한다. 시장 값이 없는 행(서버가 추정하지 않음)은 "시장 — 서버 사유"로 남긴다. 분류 변경·삭제는 서버가 선언한 계약 공백 줄.
   */
  import type { WatchRow } from '../../data/discover';
  import { reasonText } from '../../blank';
  import { demandTopics, desk, exposeLive } from '../../data/client.svelte';
  import { kstStamp, pct } from '../../format';
  import { analysisPath } from '../../nav';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import Term from '../../widgets/Term.svelte';
  import Section from '../auto/Section.svelte';
  import StateLine from '../brief/StateLine.svelte';
  import RowDefects from '../brief/RowDefects.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import { discoverState as st } from './state.svelte';
  import { priceText, virtualWindow, scrollToRow } from './view';

  $effect(() => demandTopics('discover-watch', ['watchlist']));

  const topic = $derived(desk.watchlist);
  // ⑩ 보이는 종목을 수집기가 오늘 1분봉으로 받게 알린다(정민님 결정 2026-10-13 — 수요 알림만, 판정·주문과 무관). 관심 목록.
  $effect(() => {
    const rows = topic.env?.data.rows;
    if (!rows) return;
    return exposeLive('LIST', rows.flatMap((r) => (r.market && r.symbol ? [{ market: r.market, symbol: r.symbol }] : [])));
  });

  const ROW = 72;
  let viewport = $state<HTMLDivElement | null>(null);
  let scrollTop = $state(0);
  let height = $state(560);
  let frame = 0;

  function keyOf(row: WatchRow): string {
    return `${row.market ?? '?'}:${row.symbol ?? ''}`;
  }

  function visible(rows: readonly WatchRow[]): WatchRow[] {
    return rows.filter((r) => (st.watchInactive || r.active !== false) && (st.watchMarket === 'all' || r.market === st.watchMarket));
  }

  function onScroll() {
    if (frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      if (viewport) scrollTop = viewport.scrollTop;
    });
  }

  $effect(() => () => {
    if (frame) cancelAnimationFrame(frame);
  });

  function onKey(event: KeyboardEvent, rows: WatchRow[]) {
    if (event.target !== viewport || rows.length === 0) return;
    const at = Math.max(0, rows.findIndex((r) => keyOf(r) === st.watchSelected));
    let next = at;
    if (event.key === 'ArrowDown' || event.key === 'j' || event.key === 'J') next = Math.min(rows.length - 1, at + 1);
    else if (event.key === 'ArrowUp' || event.key === 'k' || event.key === 'K') next = Math.max(0, at - 1);
    else return;
    event.preventDefault();
    st.watchSelected = keyOf(rows[next]);
    if (viewport) viewport.scrollTop = scrollToRow(viewport.scrollTop, height, ROW, next);
  }

  // 미니 차트(차트 코드)는 상세를 처음 그릴 때 받는다 — 시장 후보 페이지 첫 청크에 섞이지 않게.
  let mini: Promise<typeof import('./WatchMiniChart.svelte')> | null = null;
  const miniModule = () => (mini ??= import('./WatchMiniChart.svelte'));

  function openAnalysis(row: WatchRow) {
    if (row.market && row.symbol) router.navigate(analysisPath(row.market, row.symbol));
  }
</script>

<div class="watch">
  <TopicBody state={topic} topic="watchlist">
    {#snippet skeleton()}<SkLines lines={10} />{/snippet}
    {#snippet children(env)}
      {@const d = env.data}
      {#if d.rows === null}
        <StateLine state={d.state} />
        <p class="blank">관심종목 — {d.rows_blank_reason ?? d.state.blank_reason ?? '구획 없음'}</p>
      {:else}
        {@const rows = visible(d.rows)}
        {@const selected = rows.find((r) => keyOf(r) === st.watchSelected) ?? rows[0] ?? null}
        {@const win = virtualWindow(scrollTop, height, ROW, rows.length, 6)}
        <div class="bar">
          <Segmented
            label="시장"
            options={[
              { id: 'all', label: `전부 ${d.rows.length}` },
              { id: 'KR', label: `국장 ${d.counts?.KR ?? '—'}` },
              { id: 'US', label: `미장 ${d.counts?.US ?? '—'}` },
            ]}
            value={st.watchMarket}
            onchange={(m) => (st.watchMarket = m)}
          />
          <label class="inactive"><input type="checkbox" bind:checked={st.watchInactive} /> 비활성 포함</label>
          {#if d.counts && d.counts.unknown > 0}<span class="note">서버가 시장을 보내지 않은 행 {d.counts.unknown}건 — 전부에서만 보임</span>{/if}
          <span class="note">
            뉴스 {d.news.generated_at ? kstStamp(d.news.generated_at, now.minute) : '—'}{#if d.news.failed_symbols} · 수집 실패 {d.news.failed_symbols}종목{/if}
            · 공시 {d.disclosures.state.as_of ? kstStamp(d.disclosures.state.as_of, now.minute) : '—'}
          </span>
        </div>
        <div class="split">
          <div class="list-wrap">
            {#if rows.length === 0}
              <p class="blank">조건에 맞는 관심종목 없음</p>
            {:else}
              <div
                class="list"
                bind:this={viewport}
                bind:clientHeight={height}
                onscroll={onScroll}
                onkeydown={(e) => onKey(e, rows)}
                tabindex="0"
                role="listbox"
                aria-label="관심종목 목록 — 화살표·J·K 로 이동"
                aria-activedescendant={selected ? `watch-${keyOf(selected)}` : undefined}
              >
                <div class="body" style:height="{win.total}px">
                  <div class="slice" style:transform="translateY({win.offset}px)">
                    {#each rows.slice(win.start, win.end) as r (keyOf(r))}
                      <div
                        class="item"
                        class:on={selected !== null && keyOf(r) === keyOf(selected)}
                        class:inactive={r.active === false}
                        role="option"
                        id="watch-{keyOf(r)}"
                        aria-selected={selected !== null && keyOf(r) === keyOf(selected)}
                        tabindex="-1"
                        onclick={() => (st.watchSelected = keyOf(r))}
                        onkeydown={(e) => {
                          if (e.key === 'Enter' || e.key === ' ') {
                            e.preventDefault();
                            st.watchSelected = keyOf(r);
                          }
                        }}
                      >
                        <span class="l1">
                          <span class="nm">{r.name ?? r.symbol ?? '이름 없음'}</span>
                          <span class="mono dim">{r.symbol}</span>
                          <span class="mk">{r.market ?? `시장 — ${reasonText(r.blank_reason)}`}</span>
                          <span class="px tnum" class:stale={r.price.stale === true}>
                            {priceText(r.price.current, r.market ?? 'KR')}
                            {#if r.price.change_pct !== null}<span class="chg" class:up={r.price.change_pct > 0} class:down={r.price.change_pct < 0}>{pct(r.price.change_pct)}</span>{/if}
                          </span>
                        </span>
                        <span class="l2">
                          <Term domain="registration" code={r.registration_source} empty={`등록 경로 — ${reasonText(r.blank_reason)}`} />
                          {#if r.action_state} · <Term domain="watchAction" code={r.action_state} />{/if}
                          {#if r.scan} · 오늘 스캔 {r.scan.rank ?? '—'}위{#if r.scan.grade} · {r.scan.grade}{/if}{/if}
                          {#if r.runner && r.runner.length} · 러너 <Term domain="candidateState" code={r.runner[0].state} />{/if}
                          · 뉴스 {r.news_count}{#if r.news[0]?.published_at} (최신 {kstStamp(r.news[0].published_at, now.minute)}){/if}
                          · 공시 {r.disclosure_count}{#if r.disclosures[0]} (최신 {r.disclosures[0].accepted_at ? kstStamp(r.disclosures[0].accepted_at, now.minute) : (r.disclosures[0].filed_date ?? '')}){/if}
                        </span>
                      </div>
                    {/each}
                  </div>
                </div>
              </div>
            {/if}
          </div>
          <div class="detail">
            {#if selected}
              {@const r = selected}
              <Section id="watch-detail" title={r.name ?? r.symbol ?? '이름 없음'} meta={r.price.stale ? { tone: 'warn', text: 'STALE 시세' } : null}>
                <dl class="kv">
                  <div><dt>시세</dt><dd class="tnum">{priceText(r.price.current, r.market ?? 'KR')}{r.price.change_pct !== null ? ` (${pct(r.price.change_pct)})` : ''}{r.price.as_of ? ` · ${kstStamp(r.price.as_of, now.minute)}` : ''}{r.price.basis ? ` · ${r.price.basis}` : ''}</dd></div>
                  <div><dt>분류</dt><dd><Term domain="classification" code={r.classification} empty="분류 없음" />{#if r.action_state} · <Term domain="watchAction" code={r.action_state} />{/if}</dd></div>
                  <div>
                    <dt>등록</dt>
                    <dd>
                      <Term domain="registration" code={r.registration_source} empty="—" />{r.registered_at ? ` · ${r.registered_at}` : ''}
                      {#if r.registration.kind}
                        · <Term domain="registration" code={r.registration.kind} />:
                        {#each r.registration.codes as c, i (c)}{i > 0 ? ', ' : ' '}<Term domain="strategy" code={c} />{/each}
                      {:else if r.registration.text}
                        · {r.registration.text}
                      {/if}
                    </dd>
                  </div>
                  <div>
                    <dt>봇 좌표</dt>
                    <dd>
                      {r.scan ? `오늘 스캔 ${r.scan.rank ?? '—'}위${r.scan.grade ? ` · 등급 ${r.scan.grade}` : ''}` : '오늘 스캔 목록에 없음'}
                      ·
                      {#if r.runner === null}
                        <span use:tip={d.runner_join_blank_reason}>러너 — {reasonText(d.runner_join_blank_reason)}</span>
                      {:else if r.runner.length === 0}
                        러너 후보 아님
                      {:else}
                        {#each r.runner as c, i (c.candidate_id)}
                          {i > 0 ? ' · ' : ''}<button type="button" class="link" onclick={(e) => overlays.open('drawer', { type: 'runtimeCandidate', id: c.candidate_id }, { returnFocus: e.currentTarget })}>러너 <Term domain="candidateState" code={c.state} />{#if c.wait_label} · {c.wait_label}{/if}</button>
                        {/each}
                      {/if}
                    </dd>
                  </div>
                </dl>
                {#if r.market && r.symbol}
                  {@const m = r.market}
                  {@const sym = r.symbol}
                  {#await miniModule() then Mini}
                    {#key `${m}:${sym}`}<Mini.default market={m} symbol={sym} />{/key}
                  {:catch e}
                    <p class="note">미니 차트를 불러오지 못했습니다 — {e instanceof Error ? e.message : String(e)}</p>
                  {/await}
                {:else}
                  <p class="note">60일 미니 차트 — 시장·종목 기호를 모르는 행이라 요청하지 않음</p>
                {/if}
                {#if r.blank_reason}<p class="note">{r.blank_reason}</p>{/if}
                <div class="actions">
                  <button type="button" class="btn" disabled={!r.market || !r.symbol} onclick={() => openAnalysis(r)}>종목분석 열기</button>
                  <button type="button" class="btn ghost" disabled={!r.market || !r.symbol} onclick={(e) => r.market && r.symbol && overlays.open('drawer', { type: 'symbol', market: r.market, code: r.symbol }, { returnFocus: e.currentTarget })}>퀵 드로어</button>
                  <button type="button" class="btn ghost" aria-disabled="true" use:tip={d.gaps.find((g) => g.field === 'classification_change')?.reason ?? '분류 변경·삭제 — 쓰기 경로 없음'}>분류 변경</button>
                </div>
                {#each d.gaps as g (g.field)}
                  <ContractGap field={g.field === 'classification_change' ? '분류 변경·삭제' : g.field} reason={g.reason} compact />
                {/each}
                <h3 class="h3">뉴스 {r.news_count > r.news.length ? `(최근 ${r.news.length} / ${r.news_count})` : ''}</h3>
                {#if r.news.length === 0}
                  <p class="blank">이 종목 뉴스 없음{d.news.state.blank_reason ? ` — ${d.news.state.blank_reason}` : ''}</p>
                {:else}
                  <ul class="feed">
                    {#each r.news as n, i (i)}
                      <li>
                        <span class="t tnum">{n.published_at ? kstStamp(n.published_at, now.minute) : '—'}</span>
                        {#if n.url}<a href={n.url} target="_blank" rel="noreferrer noopener">{n.title ?? '제목 없음'} ↗</a>{:else}<span use:tip={n.blank_reason ?? 'https 링크 아님 — 열지 않음'}>{n.title ?? '제목 없음'}</span>{/if}
                        <span class="dim">{n.source ?? ''}</span>
                      </li>
                    {/each}
                  </ul>
                {/if}
                <h3 class="h3">공시 {r.disclosure_count > r.disclosures.length ? `(최근 ${r.disclosures.length} / ${r.disclosure_count})` : ''}</h3>
                {#if r.disclosures.length === 0}
                  <p class="blank">이 종목 공시 없음</p>
                {:else}
                  <ul class="feed">
                    {#each r.disclosures as x, i (x.event_id ?? i)}
                      <li>
                        <span class="t tnum">{x.accepted_at ? kstStamp(x.accepted_at, now.minute) : (x.filed_date ?? '—')}</span>
                        {#if x.url}<a href={x.url} target="_blank" rel="noreferrer noopener">{x.title ?? '제목 없음'} ↗</a>{:else}<span>{x.title ?? '제목 없음'}</span>{/if}
                        <span class="dim">{x.category_label ?? ''}{#if x.importance} · <Term domain="importance" code={x.importance} />{/if}</span>
                      </li>
                    {/each}
                  </ul>
                {/if}
              </Section>
            {:else}
              <p class="blank">왼쪽에서 종목을 고르면 상세가 여기에 나온다</p>
            {/if}
          </div>
        </div>
        <RowDefects defects={d.row_defects} />
      {/if}
    {/snippet}
  </TopicBody>
</div>

<style>
  .watch {
    display: grid;
    gap: var(--sp-16);
    min-width: 0;
  }

  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 20px;
    margin-bottom: 12px;
  }

  .inactive {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .note,
  .blank {
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .dim {
    color: var(--ink3);
  }

  .split {
    display: grid;
    grid-template-columns: minmax(0, 5fr) minmax(0, 7fr);
    gap: var(--sp-24);
    min-width: 0;
  }

  @media (max-width: 1100px) {
    .split {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  .list-wrap {
    min-width: 0;
  }

  .list {
    height: min(66vh, 720px);
    overflow-y: auto;
    overscroll-behavior: contain;
    contain: strict;
    border-top: 1px solid var(--line);
    outline: none;
  }

  .list:focus-visible {
    box-shadow: inset 0 0 0 1px var(--pt);
  }

  .body {
    position: relative;
  }

  .slice {
    position: absolute;
    inset: 0 0 auto 0;
    will-change: transform;
  }

  .item {
    display: grid;
    align-content: center;
    gap: 3px;
    height: 72px;
    padding: 6px 10px;
    border-bottom: 1px solid var(--line);
    cursor: pointer;
    contain: layout paint;
  }

  .item:hover,
  .item.on {
    background: var(--s1);
  }

  .item.on {
    background: var(--s3);
  }

  .item.inactive .nm {
    color: var(--ink3);
  }

  .l1 {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-width: 0;
    font-size: var(--fs-14);
  }

  .l1 .nm {
    font-weight: 500;
    color: var(--ink);
  }

  .mk {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .px {
    margin-left: auto;
    white-space: nowrap;
  }

  .px.stale {
    color: var(--ink3);
  }

  .chg {
    margin-left: 6px;
    font-size: var(--fs-12);
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  .l2 {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
    line-height: 1.35;
  }

  .kv {
    display: grid;
    gap: 6px;
    margin: 0 0 10px;
  }

  .kv div {
    display: grid;
    grid-template-columns: 5em minmax(0, 1fr);
    gap: 10px;
    font-size: var(--fs-14);
  }

  .kv dt {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .kv dd {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin: 10px 0;
  }

  .btn {
    font-size: var(--fs-13);
    color: var(--ink);
    background: var(--s2);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    padding: 5px 12px;
    cursor: pointer;
  }

  .btn.ghost {
    background: none;
  }

  .btn[aria-disabled='true'],
  .btn:disabled {
    color: var(--ink3);
    cursor: not-allowed;
  }

  .link {
    padding: 0;
    font: inherit;
    color: var(--ink2);
    background: none;
    border: 0;
    cursor: pointer;
  }

  .link:hover {
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .h3 {
    margin: 16px 0 6px;
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
  }

  .feed {
    display: grid;
    gap: 6px;
    padding: 0;
    margin: 0;
    list-style: none;
    font-size: var(--fs-13);
  }

  .feed li {
    display: grid;
    grid-template-columns: 9ch minmax(0, 1fr);
    column-gap: 10px;
    overflow-wrap: anywhere;
  }

  .feed li .dim {
    grid-column: 2;
  }

  .feed a {
    color: var(--ink);
  }

  .t {
    color: var(--ink3);
  }
</style>
