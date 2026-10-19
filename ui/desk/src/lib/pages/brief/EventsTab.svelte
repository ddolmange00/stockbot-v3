<script lang="ts">
  import { say } from '../../glossary';
  /**
   * 이벤트(§5.1 · §15) — ui.event_radar.v1 한 흐름 피드(서버 순서). 필터 = 유형 칩(공시·뉴스·인물·지분) · 시장(머리줄) ·
   * 중요도(응답에 실제로 있는 값만 칩으로 — 뉴스는 생산자 중요도가 없어 중요도를 고르면 빠진다. 지분 중요도는 생산자 선언 규칙).
   * 지분 변동은 시장마다 마지막 제출일 분이 행으로 오고, "〈시장〉 오늘(〈현지 날짜〉) n건 · 마지막 제출 〈날짜〉(〈n〉건)"을
   * 시장별로 따로 말한다(국장·미장 탭 = 그 시장 줄, 통합 = 합계 줄 + 시장 줄).
   * "관심만" = 사건 행의 종목(시장·코드)이 정민님 관심 목록(C10 원장 `ui.interest_list.v1` — 은퇴한 legacy `ui.watchlist.v1` 대신)에 있는
   * 것만 거른다(켤 때만 읽음 — 거르기만, 표지를 만들지 않음). 원장을 못 읽으면 거르지 않고 그 사유를 적는다. 제목 기반 AI 메모는 4단 해석 밖에
   * 따로("AI 메모 · 제목 기반").
   */
  import { NO_REASON } from '../../blank';
  import { desk } from '../../data/client.svelte';
  import { marketItems } from '../../data/interestList';
  import { interestList as il } from '../../shell/interest.svelte';
  import { EVENT_TYPES, type EventRow, type EventType, type Row } from '../../data/briefing';
  import { currentError } from '../../data/protocol';
  import { cellEntries, cellReason } from '../../data/reason';
  import { now } from '../../now.svelte';
  import type { BriefMarket } from '../../router.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkFeed from '../../widgets/skeleton/SkFeed.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import ToggleChip from '../../widgets/ToggleChip.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import Mark from '../../widgets/state/Mark.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import EventDetail from './EventDetail.svelte';
  import EventTable from './EventTable.svelte';
  import { oneLine } from './event';
  import { EVENT_TYPE_LABEL } from './EventLine.svelte';
  import Region from './Region.svelte';
  import TopicBody from './TopicBody.svelte';
  import RowDefects from './RowDefects.svelte';
  import { byMarket, generatedLine, scalarText, sourcesLine, unknownMarketCount, unknownMarketNote } from './view';

  let { market }: { market: BriefMarket } = $props();

  // 유형 = 하나 고르기(2026-10-11 D3 — 칩 넷 대신 구간 단추), 중요도 = 드롭다운(R10).
  let typeSel = $state<'ALL' | EventType>('ALL');
  let importance = $state<string | null>(null);

  // 시장을 바꾸면 중요도 선택을 비운다 — 다른 시장에 그 중요도 값이 없어 피드가 소리 없이 비는 일을 막는다.
  let lastMarket: BriefMarket | null = null;
  $effect.pre(() => {
    if (lastMarket !== null && lastMarket !== market) importance = null;
    lastMarket = market;
  });

  const FEED_ROWS = 10;
  const topic = $derived(desk.eventRadar);
  const all = $derived(topic.env?.data.items ?? []);
  const items = $derived(byMarket(all, market));
  /** 국장·미장으로 거를 때 빠지는 시장 미상 사건(인물 원문 등). */
  const unknown = $derived(unknownMarketNote(unknownMarketCount(byMarket(all, market))));
  /** 응답에 실제로 있는 중요도 값(처음 나온 순서). */
  const levels = $derived([...new Set(items.map((e) => e.importance).filter((x): x is string => x !== null))]);
  // 관심종목만 — 켤 때만 관심종목 주제를 요구하고, 활성 행의 시장:코드 집합으로 거른다.
  let watchOnly = $state(false);
  $effect(() => {
    if (watchOnly) void il.load();
  });
  /** 관심 원장을 읽었으면 그 종목 키, 못 읽었으면(받는 중 · 기록 못 읽음) null — 그때는 거르지 않는다. */
  const watchKeys = $derived.by(() => {
    const data = il.data;
    if (!watchOnly || data === null || data.ledger.status === 'UNREADABLE') return null;
    return new Set((['KR', 'US'] as const).flatMap((m) => marketItems(data, m).map((i) => `${m}:${i.symbol}`)));
  });
  const watched = (e: (typeof items)[number]) => watchKeys === null || e.symbols.some((s) => watchKeys.has(`${s.market ?? e.market}:${s.code}`));
  const feed = $derived(items.filter((e) => (typeSel === 'ALL' || e.type === typeSel) && (importance === null || e.importance === importance) && (!watchOnly || watched(e))));

  // 원문 기반 해석이 없는 행 — 사유를 행마다 쓰지 않고 머리에서 한 번 센다(사유 원문의 첫 마디별 건수는 툴팁).
  const missing = $derived.by(() => {
    const counts = new Map<string, number>();
    let n = 0;
    for (const e of feed) {
      if (oneLine(e.interpretation, e.reaction) !== null) continue;
      n += 1;
      const r = (e.interpretation?.blank_reason ?? e.blank_reason ?? NO_REASON).split(' — ')[0];
      counts.set(r, (counts.get(r) ?? 0) + 1);
    }
    const ranked = [...counts].sort((a, b) => b[1] - a[1]);
    return n === 0 ? null : { n, top: ranked[0][0], tip: ranked.map(([r, c]) => `${r} ${c}건`).join(String.fromCharCode(10)) };
  });

  // 넓은 화면(≥1280px) = 목록 오른쪽에 고른 사건 상세(처음엔 첫 행), 좁은 화면 = 행을 누르면 P-06.
  let wide = $state(false);
  $effect(() => {
    const mq = window.matchMedia('(min-width: 1280px)');
    const set = () => (wide = mq.matches);
    set();
    mq.addEventListener('change', set);
    return () => mq.removeEventListener('change', set);
  });
  let selectedId = $state<string | null>(null);
  const selected = $derived(feed.find((e) => e.id === selectedId) ?? feed[0] ?? null);
  function pick(e: EventRow) {
    if (wide) selectedId = e.id;
    else overlays.open('modal', { type: 'event', source: 'events', id: e.id });
  }
  /** 막대 끝 = 원천 구획 상태(§15 state — 공시·뉴스·인물·지분·미장) + 보이는 건수(+ 시장 미상), 원천 절이 없으면 봉투 생성 시각. */
  const line = $derived.by(() => {
    const env = topic.env;
    if (!env) return null;
    const extra = `${feed.length}/${items.length}건${unknown ? ` · ${unknown}` : ''}`;
    return env.data.sources.length ? sourcesLine(env.data.sources, now.ms, extra) : generatedLine(env.generated_at, now.ms, extra);
  });

  // SB-52: 칸의 빈 사유는 따로 항목이 아니라 그 칸 옆(data/reason.ts cellEntries · cellReason).
  const rowText = (r: Row) =>
    cellEntries(r)
      .map(([k, v]) => {
        const why = v === null ? cellReason(r, k) : null;
        return why === null ? `${k} ${scalarText(v)}` : `${k} — (${why})`;
      })
      .join(' · ');
  import ContractGap from '../../widgets/state/ContractGap.svelte';
</script>

<!-- TERDIEN 시안 BRIEF §1-7: 공시·뉴스 호재/악재/중립 한 줄과 항목별 표지 — 이벤트 계약(ui.event_radar.v1)에 판정 필드가 없다. -->
<ContractGap field="공시·뉴스 호재·악재·중립 판정과 건수(한 줄 + 항목 표지)" reason="ui.event_radar.v1 행에 호재/악재/중립 판정 없음(direction_risk 는 구조 없는 원문) — 판정 필드 계약 필요" />

<div class="events">
  <!-- 막대의 줄바꿈은 데이터와 무관하다: 중요도 칩 묶음은 고정 기준 폭(넘치면 가로로 밀림), 원천 줄은 기준 폭 0(CLS 0). -->
  <div class="bar">
    <Segmented
      label="유형"
      options={[{ id: 'ALL', label: '전체' }, ...EVENT_TYPES.map((t) => ({ id: t, label: EVENT_TYPE_LABEL[t] }))]}
      value={typeSel}
      onchange={(v: string) => (typeSel = v === 'ALL' ? 'ALL' : (v as EventType))}
    />
    <label class="grp">
      <span class="k">중요도</span>
      <select class="sel" value={importance ?? ''} disabled={topic.env === null} onchange={(ev) => (importance = ev.currentTarget.value || null)}>
        <option value="">전체</option>
        {#each levels as lv (lv)}<option value={lv}>{say('importance', lv, lv)}</option>{/each}
      </select>
    </label>
    <ToggleChip label="관심만" pressed={watchOnly} ontoggle={() => (watchOnly = !watchOnly)} />
    {#if watchOnly && watchKeys === null}<span class="meta tone-muted">관심 목록 {il.data ? `기록을 읽지 못해 거르지 않음 — ${il.data.ledger.blank_reason ?? NO_REASON}` : (il.note ?? '받는 중 — 그동안 거르지 않음')}</span>{/if}
    <span class="meta tone-{line?.tone ?? 'muted'}" use:tip={line?.tip ?? null}>{line?.text ?? ''}</span>
  </div>

  <!-- 지분 줄은 늘 한 줄 자리(값 전 = 골격, 실패 = "—") — 아래 피드가 밀리지 않는다. 글줄은 span 하나로 감싼다(flex 항목 경계에서
       낱말 사이 공백이 사라지지 않게). -->
  <p class="own">
    {#if topic.env?.data.ownership}
      {@const o = topic.env.data.ownership}
      {@const m = o.by_market?.[market] ?? null}
      {#if m}
        <span
          >지분 변동 오늘(<span class="tnum">{m.today ?? '—'}</span>) <b class="tnum">{m.today_count ?? '—'}</b>건 · 마지막 제출
          <span class="tnum">{m.latest_filed_date ?? '—'}</span>(<span class="tnum">{m.latest_day_count ?? '—'}</span>건){#if m.blank_reason}<span
              class="dim"> — {m.blank_reason}</span
            >{/if}</span
        >
      {:else}
        <span
          >지분 변동 오늘 <b class="tnum">{o.today_count ?? '—'}</b>건 · 마지막 제출 <span class="tnum">{o.latest_filed_date ?? '—'}</span>(<span
            class="tnum">{o.latest_day_count ?? '—'}</span
          >건){#if o.blank_reason}<span class="dim"> — {o.blank_reason}</span>{/if}</span
        >
      {/if}
    {:else if topic.env}
      <span class="dim">지분 변동 요약 없음(ownership 없음)</span>
    {:else if currentError(topic) !== null}
      <span class="dim">지분 변동 —</span>
    {:else}
      <Skeleton width="min(320px, 80%)" height="12px" />
    {/if}
  </p>

  <section aria-labelledby="ev-feed">
    <h2 id="ev-feed" class="visually-hidden">이벤트 피드</h2>
    <Region minHeight="calc(36px * {FEED_ROWS})">
      <TopicBody state={topic} topic="eventRadar">
        {#snippet skeleton()}<SkFeed rows={FEED_ROWS} />{/snippet}
        {#snippet children(env)}
          {#if feed.length === 0}
            {#if env.data.blank_reason}
              <Blank reason={env.data.blank_reason} compact />
            {:else}
              <p class="none">사건 0건 — 받은 {env.data.items.length}건 중 시장·유형·중요도 필터가 맞는 사건 없음</p>
            {/if}
          {:else}
            {#if missing}
              <p class="miss"><Mark tone="muted" label="원문 기반 해석 없음" reason={missing.tip} text="원문 기반 해석 없음 {missing.n}/{feed.length} · {missing.top}" /></p>
            {/if}
            <div class="split" class:wide>
              <div class="list"><EventTable rows={feed} selected={wide ? (selected?.id ?? null) : null} onpick={pick} /></div>
              {#if wide}
                <aside class="pane" aria-label="고른 사건 상세">
                  {#if selected}
                    <h3 class="pt">{selected.title ?? selected.id}</h3>
                    <EventDetail ev={selected} uid="pane" />
                  {/if}
                </aside>
              {/if}
            </div>
          {/if}
          <RowDefects defects={env.data.row_defects} cuts={env.data.list_cuts} />
        {/snippet}
      </TopicBody>
    </Region>
  </section>

  {#if topic.env?.data.ai_notes}
    {@const a = topic.env.data.ai_notes}
    <details class="notes">
      <summary>
        AI 메모 · 제목 기반 — 국장 뉴스 {a.kr_news_notes?.length ?? '—'} · 미장 뉴스 {a.news_notes?.length ?? '—'}{a.model ? ` · ${a.model}` : ''}
      </summary>
      {#if a.kr_news_notes === null && a.news_notes === null}
        <p class="own-sum">메모 없음 — {a.blank_reason ?? NO_REASON}</p>
      {:else}
        <ul>
          {#each [...(a.kr_news_notes ?? []), ...(a.news_notes ?? [])] as r, i (i)}<li>{rowText(r)}</li>{/each}
        </ul>
      {/if}
      {#if a.ownership_summary}<p class="own-sum">지분 요약 — {a.ownership_summary}</p>{/if}
    </details>
  {/if}
</div>

<style>
  .events {
    display: grid;
    gap: 16px;
    min-width: 0;
  }

  /* 칸이 내용의 최소 폭(한 줄 칩 묶음 등)으로 페이지를 넓히지 않게 — 넘치는 묶음은 제 안에서 가로로 민다. */
  .events > * {
    min-width: 0;
  }

  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 16px;
  }

  .grp {
    display: flex;
    flex-wrap: nowrap;
    align-items: center;
    gap: 8px;
  }

  /* 중요도 칩은 가려지지 않게 줄을 바꾼다(가로로 밀어 숨기지 않음). */
  .levels {
    flex: 1 1 360px;
    min-width: 0;
    flex-wrap: wrap;
  }

  .k,
  .meta,
  .none,
  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .k {
    flex: none;
  }

  /* 기준 폭 0 · 한 줄 높이 — 원천 문구가 생겨도 줄바꿈 위치와 높이가 그대로다. */
  /* 원천 상태 · 건수 · 시장 미상 줄 = 늘 제 줄 한 줄(값 전에는 빈 줄) — 칩 묶음 폭에 밀려 사라지지 않고, 값이 와도 높이가 같다. */
  .meta {
    flex: 1 0 100%;
    min-width: 0;
    min-height: 18px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* 상태 색은 앞 점에만 — 글자는 흐리게(§4.6 2026-09-27 "주의 문구가 사방에 너무 많아"). */
  .meta.tone-warn::before {
    content: '';
    display: inline-block;
    width: 6px;
    height: 6px;
    margin-right: 6px;
    border-radius: 50%;
    vertical-align: 1px;
    background: var(--warn);
  }

  .meta.tone-crit::before {
    content: '';
    display: inline-block;
    width: 6px;
    height: 6px;
    margin-right: 6px;
    border-radius: 50%;
    vertical-align: 1px;
    background: var(--crit);
  }

  /* 목록 | 고른 사건 상세(넓은 화면, D3). 상세 칸은 머리 밑에 붙어 따라오고 길면 제 안에서 내린다. */
  .split {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 24px;
    align-items: start;
  }

  .split.wide {
    grid-template-columns: minmax(0, 7fr) minmax(0, 5fr);
  }

  .list {
    display: grid;
    min-width: 0;
  }

  .pane {
    position: sticky;
    top: calc(var(--masthead-h) + 12px);
    max-height: calc(100dvh - var(--masthead-h) - 24px);
    overflow-y: auto;
    display: grid;
    align-content: start;
    gap: 10px;
    min-width: 0;
    padding-left: 20px;
    border-left: 1px solid var(--line);
  }

  .pt {
    font-size: var(--fs-16);
    font-weight: 600;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .miss {
    display: flex;
    align-items: center;
    margin-bottom: 6px;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .sel {
    height: 30px;
    padding: 0 8px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    background: var(--s1);
    color: var(--ink);
    font-size: var(--fs-13);
  }

  .own {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    min-height: 20px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .own b {
    font-weight: 600;
    color: var(--ink);
  }



  .note {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 8px;
    padding: 0 0 8px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .impact {
    color: var(--ink2);
  }

  .ai {
    flex: none;
    color: var(--ink2);
    background: var(--s2);
    border-radius: var(--r-chip);
    padding: 0 6px;
  }

  .notes summary {
    cursor: pointer;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .notes ul {
    display: grid;
    gap: 4px;
    padding: 8px 0;
    font: 400 var(--fs-12) / 1.5 var(--f-mono);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .own-sum {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

</style>
