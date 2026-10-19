<script lang="ts">
  /**
   * 시장 후보 · 후보(§5.3 · 계약 §17 `ui.discover.v1`) — 러너의 그 시장 열린 후보(구 Python 표시 스캔은 원천이 아니다 — ③,
   * 리드 6e 2026-10-14). 국장·미장 같은 깊이.
   * - 맨 위: 오늘 후보(봇 등록부 `ui.lists.v1` 의 CANDIDATE — 무장 · 발화 · 주문 대기, 들어온 때 · 진입가까지 % · 점수, 오늘 빠진 종목은 회색 줄과
   *   서버 사유 — DESK-1018 §3.7). 그 아래가 그 시장 열린 후보 전체(발굴 순).
   * - 위: 거르기 드롭다운 한 줄(시장 · 러너 행의 서버 값) + 러너 한 줄(열린 후보 수 · 역 건수 · 러너 기록 시각, 원천 문제는 점 표지).
   * - 가운데: 러너 후보 목록(서버 순서 = 최근 발굴 먼저) — 행을 누르면 러너 후보 서랍(등급·화면·검색식·발견 태그·자본 순위·수급).
   * - 아래: 장기 편입 후보(core) — 접힌 한 줄(러너 후보가 없으면 펼친다).
   * 값은 서버 그대로. 없는 값은 사유(표지 툴팁)로. 순위·점수·추천을 만들지 않는다.
   */
  import type { DiscoverMarket } from '../../data/discover';
  import { reasonText } from '../../blank';
  import { demandTopics, desk } from '../../data/client.svelte';
  import type { DiscoverTopicId } from '../../data/protocol';
  import { ago, kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Mark from '../../widgets/state/Mark.svelte';
  import Term from '../../widgets/Term.svelte';
  import RowDefects from '../brief/RowDefects.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import { sourceLine } from '../auto/view';
  import BotListTab from './BotListTab.svelte';
  import CandidateList from './CandidateList.svelte';
  import FilterBar from './FilterBar.svelte';
  import { discoverState as st } from './state.svelte';
  import { COMPARE_MAX, countText, filterOptions, filterRows, pruneSelection, scoreText } from './view';

  st.fromUrl();

  const market = $derived(st.market);
  const topicId = $derived<DiscoverTopicId>(market === 'KR' ? 'discoverKr' : 'discoverUs');
  $effect(() => demandTopics(`discover-${market}`, [topicId]));

  const topic = $derived(market === 'KR' ? desk.discoverKr : desk.discoverUs);
  const counts = $derived(topic.env?.data.counts ?? desk.discoverKr.env?.data.counts ?? desk.discoverUs.env?.data.counts ?? null);

  function openCompare(event: Event) {
    overlays.open('modal', { type: 'compare' }, { returnFocus: event.currentTarget as HTMLElement });
  }
</script>

<div class="page" data-market={market}>
  <TopicBody state={topic} topic={topicId}>
    {#snippet skeleton()}<div class="sk"><SkLines lines={2} /><SkLines lines={8} /></div>{/snippet}
    {#snippet children(env)}
      {@const d = env.data}
      {@const r = d.runner}
      {@const all = r.rows ?? []}
      {@const options = filterOptions(all)}
      {@const selection = pruneSelection(st.filters[market], options)}
      {@const shown = r.rows ? filterRows(r.rows, selection) : null}
      {@const src = r.runtime_source}
      {@const cut = d.cuts.find((c) => c.list.endsWith('.runner.rows')) ?? null}

      <!-- 러너 한 줄(맨 위 결론 줄, 정민님 10-19 시안) — 열린 후보 수 · 역 건수 · 러너 기록 시각(원천 문제는 점 표지 + 툴팁). -->
      <p class="status">
        <span>러너 열린 후보 <b class="tnum">{countText(counts?.[market].runner ?? null)}</b></span>
        {#if r.lanes}
          {#each r.lanes.filter((l) => l.count > 0) as l (`${l.state}:${l.entry_state ?? ''}`)}
            <span class="dim"><Term domain="candidateState" code={l.state} />{#if l.entry_state} · <Term domain="entryState" code={l.entry_state} />{/if} <span class="tnum">{l.count}</span></span>
          {/each}
        {/if}
        {#if src.as_of}<span class="dim" use:tip={sourceLine(src).tip}>러너 기록 {kstStamp(src.as_of, now.minute)} ({ago(src.as_of, now.minute)})</span>{/if}
        {#if src.status !== 'READY' || r.blank_reason}
          <Mark reason={reasonText(r.blank_reason ?? src.blank_reason, src.status)} tone={src.status === 'READY' ? 'muted' : 'warn'} label="러너 원천" text={src.status === 'READY' ? null : '러너 준비 안 됨'} />
        {/if}
      </p>

      <div class="bar">
        <FilterBar
          {market}
          {counts}
          {options}
          rows={all}
          {selection}
          onmarket={(m: DiscoverMarket) => st.setMarket(m)}
          onchange={(next) => (st.filters = { ...st.filters, [market]: next })}
        />
        {#if st.compare.length > 0}
          <span class="cmp">
            비교 {st.compare.length}/{COMPARE_MAX}
            <button type="button" class="btn" onclick={openCompare}>비교 열기</button>
            <button type="button" class="link" onclick={() => (st.compare = [])}>비우기</button>
          </span>
        {/if}
      </div>

      <!-- 오늘 후보(봇 등록부, DESK-1018 §3.7) — 시장 고르기는 위 줄 것. -->
      <BotListTab kind="CANDIDATE" toolbar={false} />

      {#if shown}
        {#if shown.length === 0}
          <p class="blank">{all.length > 0 ? '거른 조건에 맞는 러너 후보 없음' : '러너가 이 시장에 연 후보 없음'}</p>
        {:else}
          <p class="meta dim">
            {shown.length === all.length ? `${shown.length}종목 · 최근 발굴 먼저` : `${shown.length}/${all.length}종목 · 거른 결과`}{#if cut} · 러너 열린 후보 {countText(cut.total_count)} 중 앞 {cut.shown}{/if}
          </p>
          <CandidateList rows={shown} {market} />
        {/if}
      {:else}
        <p class="blank">러너 후보 — {reasonText(r.blank_reason ?? src.blank_reason, src.status)}</p>
      {/if}

      <!-- 장기 편입 후보 — 접힌 한 줄. 러너 후보가 없으면 펼친 채로(첫 화면이 접힌 줄뿐이지 않게, 2026-10-11 감사). -->
      <details class="more" open={!all.length}>
        <summary>장기 편입 후보(core) — {d.core.rows ? `${d.core.rows.length}행${d.core.trading_date ? ` · ${d.core.trading_date}` : ''}` : (d.core.blank_reason ?? '산출 없음')}</summary>
        {#if d.core.rows && d.core.rows.length}
          <ol class="core-list">
            {#each d.core.rows as c, i (`${c.symbol}-${i}`)}
              <li>
                <span class="tnum dim">{c.position ?? '—'}</span>
                <button type="button" class="link nm" onclick={(e) => c.symbol && overlays.open('drawer', { type: 'symbol', market, code: c.symbol }, { returnFocus: e.currentTarget })}>{c.name ?? c.symbol ?? '이름 없음'}</button>
                <span class="dim">{c.sector ?? ''}</span>
                <span class="tnum">{scoreText(c.composite_score)}</span>
              </li>
            {/each}
          </ol>
        {/if}
      </details>

      <RowDefects defects={d.row_defects} cuts={d.cuts.filter((c) => c !== cut)} />
    {/snippet}
  </TopicBody>
</div>

<style>
  .page {
    display: grid;
    gap: var(--sp-12);
    min-width: 0;
  }

  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: 8px 20px;
  }

  .cmp {
    display: inline-flex;
    align-items: center;
    gap: 10px;
    font-size: var(--fs-13);
  }

  /* 비교 단추 — 잉크 면(시안), 테두리 상자 아님. */
  .btn {
    height: 30px;
    padding: 0 14px;
    border: 0;
    border-radius: 6px;
    background: var(--ink);
    color: var(--bg);
    font: inherit;
    font-size: var(--fs-13);
    font-weight: 600;
    cursor: pointer;
  }

  .link {
    padding: 0;
    font-size: var(--fs-13);
    color: var(--ink2);
    background: none;
    border: 0;
    cursor: pointer;
    text-align: left;
    overflow-wrap: anywhere;
  }

  .link:hover {
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .nm {
    color: var(--ink);
    font-weight: 500;
    font-size: var(--fs-14);
  }

  .sk {
    display: grid;
    gap: 16px;
  }

  /* 결론 줄(맨 위) — 열린 후보 수를 크게, 나머지는 1px 줄 사이 고정폭 한 줄. */
  .status {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 16px;
    margin: 0;
    padding: 6px 0;
    border-top: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .status > span:first-child {
    font-size: var(--fs-15);
    font-weight: 700;
    color: var(--ink);
  }

  .status b {
    color: var(--ink);
    font-weight: 700;
  }

  .dim {
    color: var(--ink3);
  }

  .blank {
    font-size: var(--fs-14);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .meta {
    margin: 0 0 4px;
    font-size: var(--fs-12);
  }

  .more summary {
    cursor: pointer;
    font-size: var(--fs-13);
    color: var(--ink2);
    padding: 8px 0;
    border-top: 1px solid var(--line);
    overflow-wrap: anywhere;
  }

  .core-list {
    display: grid;
    gap: 6px;
    padding: 0;
    margin: 4px 0 8px;
    list-style: none;
    font-size: var(--fs-13);
    /* 열 폭을 내용에 맞춘다 — 넓은 화면에서 이름과 점수 사이가 1,000px 넘게 벌어지지 않게(2026-10-11 감사). */
    max-width: 760px;
  }

  .core-list li {
    display: grid;
    grid-template-columns: 3ch minmax(0, 1.5fr) minmax(0, 1fr) 6ch;
    gap: 10px;
    align-items: baseline;
  }
</style>
