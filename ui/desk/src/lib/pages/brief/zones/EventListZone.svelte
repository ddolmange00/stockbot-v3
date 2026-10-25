<script lang="ts">
  /**
   * 공시 · 뉴스 목록(2026-10-25 재구성 — 승인 시안 BriefPC 띠 5, 정민님 "공시에 뉴스에 다 없어졌는데?"). 원천 = ui.event_radar.v1 `items`
   * 를 유형으로만 거른다(시장 = byMarket — 화면이 시장을 추측하지 않음):
   *   filing = 공시(DISCLOSURE) · 지분 보고(OWNERSHIP) — 서버 중요도 높음 · 매우 높음 행 먼저(서버 선언 규칙 `importance`, 화면은 고르지 않고
   *            그 값으로 나눌 뿐), 행 = 종목 · 제목 · 지분 변동(서버 key_changes 의 비율 값 그대로).
   *   news   = 뉴스(NEWS) 최신 먼저 + 인물 · 기관 발표(FIGURE).
   * 행 → 이벤트 모달(P-06), 종목 → 종목 퀵 드로어. 호재 · 악재 = 서버 `tone`(뉴스 = 종목분석 뉴스 탭과 같은 제목 판정 규칙, 국장 공시 =
   * 공시 커널 심각도 부호 — F25 BRIEF-BE). 국장 주요사항 · 실적 공시 = 서버 DART 목록(`sources.kr_disclosures`) — 행이 없으면 그 원천 줄의
   * 사유(읽기 실패 · 미수집 · 0건)를 그대로.
   */
  import { desk } from '../../../data/client.svelte';
  import { reasonText } from '../../../blank';
  import type { EventRow, SectionState } from '../../../data/briefing';
  import { kstStamp } from '../../../format';
  import { say } from '../../../glossary';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import Blank from '../../../widgets/state/Blank.svelte';
  import TopicBody from '../TopicBody.svelte';
  import { byMarket, sourcesLine, type ZoneLine } from '../view';
  import Zone from '../Zone.svelte';

  let { market, kind }: { market: BriefMarket; kind: 'filing' | 'news' } = $props();

  const topic = $derived(desk.eventRadar);
  const SHOWN = 8;
  const HIGH: readonly string[] = ['CRITICAL', 'HIGH'];
  const time = (e: EventRow) => Date.parse(e.at ?? e.date ?? e.filed_date ?? '') || 0;
  const newest = (rows: EventRow[]) => [...rows].sort((a, b) => time(b) - time(a));

  const mine = $derived(byMarket(topic.env?.data.items ?? [], market));
  const filings = $derived(newest(mine.filter((e) => e.type === 'DISCLOSURE' || e.type === 'OWNERSHIP')));
  const important = $derived(filings.filter((e) => e.importance !== null && HIGH.includes(e.importance)));
  const news = $derived(newest(mine.filter((e) => e.type === 'NEWS')));
  const figures = $derived(newest(mine.filter((e) => e.type === 'FIGURE')));

  const title = $derived(kind === 'filing' ? '공시 · 중요' : '뉴스');
  const meta = $derived.by((): ZoneLine | string => {
    const env = topic.env;
    if (!env) return 'ui.event_radar.v1';
    const names = kind === 'filing' ? ['kr_ownership_events', 'us_ownership_events', 'kr_disclosures', 'semantic_disclosures'] :['kr_market_news', 'semantic_news', 'public_figure_posts', 'semantic_figures'];
    const extra = kind === 'filing' ? `${filings.length}건 중 중요 ${important.length}` : `뉴스 ${news.length}건 · 발표 ${figures.length}건`;
    const own = kind === 'filing' ? (env.data.ownership?.by_market?.[market]?.blank_reason ?? null) : null;
    const line = sourcesLine(env.data.sources.filter(([n]) => names.includes(n)), now.ms, extra);
    return own ? { ...line, tone: line.tone === 'ok' ? 'warn' : line.tone, tip: `${line.tip} · 지분 공시 ${own}` } : line;
  });

  /** 지분 변동(서버 key_changes 의 비율 칸 그대로 — 문자열 숫자). 없으면 null. */
  function stake(e: EventRow): string | null {
    const k = e.interpretation?.key_changes;
    if (!k || typeof k !== 'object' || Array.isArray(k)) return null;
    const o = k as Record<string, unknown>;
    const after = typeof o.pct_after === 'string' ? o.pct_after : null;
    const pp = typeof o.pct_change_pp === 'string' ? Number(o.pct_change_pp) : null;
    if (after === null) return null;
    const d = pp === null || !Number.isFinite(pp) ? '' : ` (${pp > 0 ? '+' : pp < 0 ? '−' : ''}${Math.abs(pp).toFixed(2)}%p)`;
    return `지분 ${after}%${d}`;
  }

  const when = (e: EventRow) => (e.at ? kstStamp(e.at, now.minute).replace(/:\d\d$/, '') : (e.date ?? e.filed_date ?? '시각 없음'));
  const openEvent = (e: EventRow) => overlays.open('modal', { type: 'event', source: 'events', id: e.id });
  const openSymbol = (m: string | null, code: string) => m && overlays.open('drawer', { type: 'symbol', market: m, code });
  /** 화면에 보일 공시 행 = 중요 행(없으면 최신 행). */
  const filingRows = $derived((important.length > 0 ? important : filings).slice(0, SHOWN));
  const noTone = $derived(news.length > 0 && news.every((e) => e.tone === undefined));
  /** 주요사항 · 실적 공시 행이 없을 때의 한 줄 — 국장 = 서버 DART 목록 원천 줄의 사유, 미장 = 8-K 목록이 이 응답에 아직 실리지 않음. */
  function disclosureGap(sources: readonly (readonly [string, SectionState])[]): string {
    if (market === 'US') return '미장 주요 공시(8-K) — 브리핑 목록에 아직 싣지 않음(종목분석 공시 탭에만) · 이 목록은 지분 보고만';
    const kd = sources.find(([n]) => n === 'kr_disclosures')?.[1] ?? null;
    if (!kd) return '주요사항 · 실적 공시 행 0건 — 이 서버 응답에 국장 공시 목록 원천이 없음(서버 갱신 전)';
    return `주요사항 · 실적 공시 행 0건 — ${reasonText(kd.blank_reason, kd.status)}`;
  }
  /** 서버 `tone`(종목분석 뉴스 탭과 같은 제목 판정 규칙 — `stock_analysis::news_tone`)의 말. */
  const TONE_LABEL: Readonly<Record<string, string>> = { GOOD: '호재', BAD: '악재', NEUTRAL: '중립' };
</script>

<!-- 폰 메인 = 공시 5행 · 뉴스 4행(승인 시안 Main), 각주 · 인물 발표는 [전체 보기] 시트에만. -->
<Zone id={kind === 'filing' ? 'EF' : 'EN'} {title} {meta} action={{ href: '/brief/events', label: '이벤트 전체 →' }}>
  {#snippet body(brief)}
  <TopicBody state={topic} topic="eventRadar">
    {#snippet skeleton()}<SkLines lines={6} />{/snippet}
    {#snippet children(env)}
      {#if kind === 'filing'}
        {#if filings.length === 0}
          <Blank reason={env.data.ownership?.by_market?.[market]?.blank_reason ?? env.data.blank_reason ?? '이 시장 공시 행 0건'} compact />
        {:else}
          <ul class="rows">
            {#each brief ? filingRows.slice(0, 5) : filingRows as e (e.id)}
              {@const s = e.symbols[0] ?? null}
              {@const st = stake(e)}
              <li>
                {#if s}
                  <button type="button" class="nm" onclick={() => openSymbol(s.market, s.code)}>{s.name ?? s.code}</button>
                {:else}
                  <span class="nm dim">종목 없음</span>
                {/if}
                <button type="button" class="tt" onclick={() => openEvent(e)} use:tip={e.interpretation?.blank_reason ?? null}>
                  {e.title ?? e.classification?.category_label ?? e.id}{#if st}<span class="aux"> · {st}</span>{/if}
                </button>
                <span class="imp">{#if e.tone && e.type === 'DISCLOSURE'}<span class="tone t-{e.tone}" use:tip={'공시 커널 심각도 부호(러너 공시 규칙)'}>{TONE_LABEL[e.tone]}</span> {/if}{e.importance ? say('importance', e.importance, e.importance) : ''}</span>
              </li>
            {/each}
          </ul>
          {#if !brief && important.length === 0}<p class="note">서버 중요도 높음 행 0건 — 최신 {filingRows.length}건</p>{/if}
          {#if !brief && !mine.some((e) => e.type === 'DISCLOSURE')}<p class="note">{disclosureGap(env.data.sources)}</p>{/if}
        {/if}
      {:else}
        {#if news.length === 0}
          <p class="note">{market === 'KR' ? '국장' : '미장'} 뉴스 행 0건{env.data.blank_reason ? ` — ${env.data.blank_reason}` : ''}</p>
        {:else}
          <ul class="rows news">
            {#each news.slice(0, brief ? 4 : SHOWN) as e (e.id)}
              <li>
                <span class="t tnum">{when(e)}</span>
                {#if e.tone}
                  <span class="tone t-{e.tone}" use:tip={e.tone_terms?.length ? `제목 판정 말: ${e.tone_terms.join(' · ')}` : '판정 말 없음 — 제목에 호재 · 악재 사전 말이 없거나 같은 수'}>{TONE_LABEL[e.tone]}</span>
                {:else}
                  <span class="tone t-NEUTRAL" use:tip={'이 서버 응답에 제목 판정 칸이 없음 — 서버 갱신 전'}>—</span>
                {/if}
                <button type="button" class="tt one" onclick={() => openEvent(e)} use:tip={e.title}>{e.title ?? e.id}</button>
              </li>
            {/each}
          </ul>
          {#if !brief && noTone}<p class="note" use:tip={news[0]?.blank_reason ?? null}>제목 · 링크만 — 이 서버 응답에 호재 · 악재 판정 칸이 없음(서버 갱신 전)</p>{/if}
        {/if}
        {#if !brief}
        <h3 class="sub">인물 · 기관 발표</h3>
        {#if figures.length === 0}
          <p class="note">발표 행 0건</p>
        {:else}
          <ul class="rows news fig">
            {#each figures.slice(0, 4) as e (e.id)}
              <li>
                <span class="t tnum">{e.date ?? when(e)}</span>
                <button type="button" class="tt one" onclick={() => openEvent(e)} use:tip={e.title}>{e.title ?? e.id}</button>
              </li>
            {/each}
          </ul>
        {/if}
        {/if}
      {/if}
    {/snippet}
  </TopicBody>
  {/snippet}
</Zone>

<style>
  .rows {
    display: grid;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .rows li {
    display: grid;
    grid-template-columns: 96px minmax(0, 1fr) auto;
    gap: 8px;
    align-items: baseline;
    min-height: 36px;
    padding: 8px 0;
    border-top: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  .rows.news li {
    grid-template-columns: 88px 32px minmax(0, 1fr);
  }

  .rows.news.fig li {
    grid-template-columns: 88px minmax(0, 1fr);
  }

  .tone {
    font-size: var(--fs-12);
    font-weight: 600;
    white-space: nowrap;
  }

  .t-GOOD {
    color: var(--up);
  }

  .t-BAD {
    color: var(--down);
  }

  .t-NEUTRAL {
    color: var(--ink3);
  }

  .nm {
    font-weight: 600;
    text-align: left;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .nm:hover,
  .tt:hover {
    color: var(--pt);
  }

  .tt {
    min-width: 0;
    text-align: left;
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .tt.one {
    color: var(--ink);
  }

  .aux {
    color: var(--ink3);
  }

  .t,
  .imp,
  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
    white-space: nowrap;
  }

  .note {
    margin: 8px 0 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .sub {
    margin: 16px 0 4px;
    font-size: var(--fs-12);
    font-weight: 400;
    color: var(--ink3);
  }

  @media (max-width: 760px) {
    .rows li {
      grid-template-columns: 80px minmax(0, 1fr) auto;
    }

    .rows.news li {
      grid-template-columns: 72px 32px minmax(0, 1fr);
    }

    .rows.news.fig li {
      grid-template-columns: 72px minmax(0, 1fr);
    }
  }
</style>
