<script lang="ts">
  /**
   * 공시·뉴스(공시·뉴스 절 · 2026-10-14 개편 — 옛 공시·뉴스 탭, 첫 화면의 '최근 공시' 4건도 이 절로 모았다) — 공시는 같은 날 같은 제목을 한 줄로 묶고 내용 요지(원문 AI 요약, 없으면 "요지 미생성")를,
   * 원문 추출 문장은 펼치면. 위험도 거르기(서버 값). 뉴스는 제목·출처·시각(본문 해석이 있으면 한 줄). 서버 순서 = 최신 먼저.
   * [차트 구간] 보기(2026-10-11 대표님 — 차트 탭에 따로 있던 "차트 구간 공시"를 이리로): 차트에 핀으로 찍힌 공시(분석 정본
   * `disclosure_marks`) 중 지금 받은 일봉 구간 안의 것, 같은 날 같은 제목은 한 줄. 누르면 이벤트 모달.
   * 뉴스 판정(정민님 10-18 ② — 건수가 아니라 내용): 제목을 코드 규칙 사전으로 읽은 호재 · 악재 · 중립 수(서버 `news_activity`) — 최근 창 수와
   * 판정, 기준 창 수, 일별 막대(호재 위 · 악재 아래). 제목마다 판정 칩(서버 값). 국장 제목은 볼 때 최근 21일 수집분에서 읽는다(분석에 기사를 남기지 않음 —
   * 네이버 약관). 화면은 판정 · 수를 만들지 않는다.
   * 정민님 10-19 변경 4: 머리 줄("공시·뉴스 … 최근 3일") → 한 줄에 "공시 호재 · 악재 · 중립   뉴스 호재 · 악재 · 중립"(공시 = 서버
   * `disclosures.tone_counts`, 러너 공시 커널의 판정 · 뉴스 판정과 같은 최근 창) → 그 창의 행(시각 · 공시/뉴스 · 판정 · 제목, 누르면 P-06).
   * 위험도 · 차트 구간 · 요지 · 기준 창 · 일별 막대 · 기사 원문 줄은 그대로, 아래 '전부' 접힘 안에.
   * 폰(≤ 760px, 2026-10-26 — 시각 · 종류 · 판정 · 제목 네 칸이 좁게 접히던 것): 최근 창의 행 = `PhoneRow`(제목 | 판정 — 호재 빨강 ·
   * 악재 파랑, 회색 줄 = 시각 · 공시/뉴스) → 누르면 데스크와 같은 이벤트 창(P-06). 접힘 머리 · 차트 구간 줄은 누르는 높이 44px.
   */
  import type { EventRow } from '../../../data/briefing';
  import type { NewsBody, OverviewBody } from '../../../data/instrument';
  import { kstHm, tradeDay } from '../../../format';
  import { say } from '../../../glossary';
  import { now } from '../../../now.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import Segmented from '../../../widgets/Segmented.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
  import DisclosureList from '../DisclosureList.svelte';
  import EventItem from '../EventItem.svelte';

  let {
    body,
    market,
    symbol,
    marks = [],
    chartFrom = null,
  }: {
    body: NewsBody;
    market: 'KR' | 'US';
    symbol: string;
    /** 차트 공시 핀(분석 정본 개요의 disclosure_marks). */
    marks?: OverviewBody['disclosure_marks'];
    /** 지금 받은 일봉의 첫 날짜 — 차트 구간의 시작. */
    chartFrom?: string | null;
  } = $props();

  const TONE_LABEL: Readonly<Record<string, string>> = { GOOD: '호재', BAD: '악재', NEUTRAL: '중립' };
  const act = $derived(body.news_activity);
  const dt = $derived(body.disclosure_tones);
  /** 최근 창 — 서버 공시 판정 수의 창(뉴스 판정 최근 창과 같은 날), 옛 서버면 뉴스 판정의 창 끝 · 일수 그대로. 없으면 null(전부 목록만). */
  const win = $derived.by((): { from: string; to: string; days: number } | null => {
    if (dt?.window_start && dt.window_end && dt.days) return { from: dt.window_start, to: dt.window_end, days: dt.days };
    if (!act?.window_end || !act.recent_days) return null;
    const end = new Date(`${act.window_end}T00:00:00Z`);
    const start = new Date(end.getTime() - (act.recent_days - 1) * 86_400_000);
    return { from: start.toISOString().slice(0, 10), to: act.window_end, days: act.recent_days };
  });
  /** 최근 창 안의 공시 · 뉴스 — 시각(없으면 날짜) 늦은 것 먼저. */
  const recent = $derived.by(() => {
    if (!win) return [];
    const inWin = (e: EventRow) => e.date !== null && e.date >= win.from && e.date <= win.to;
    const key = (e: EventRow) => e.at ?? `${e.date ?? ''}T99`;
    return [...body.disclosures.items.filter(inWin), ...body.news.items.filter(inWin)].sort((a, b) => (key(a) < key(b) ? 1 : key(a) > key(b) ? -1 : 0));
  });
  /** 일별 막대의 높이 기준 — 창 안 하루 최대 판정 수(서버 수의 표기만). */
  const dayMax = $derived(Math.max(1, ...(act?.daily ?? []).map((d) => Math.max(d.good ?? 0, d.bad ?? 0))));
  const n = (v: number | null) => (v === null ? '—' : String(v));

  let risk = $state<string>('ALL');
  let span = $state<'all' | 'chart'>('all');
  const risks = $derived(['ALL', ...new Set(body.disclosures.items.map((e) => e.classification?.risk_level).filter((r): r is string => !!r))]);
  const disclosures = $derived(body.disclosures.items.filter((e) => risk === 'ALL' || e.classification?.risk_level === risk));
  const pinGroups = $derived.by(() => {
    const out: { key: string; date: string; title: string; ids: string[] }[] = [];
    for (const m of marks) {
      if (m.date === null || (chartFrom !== null && m.date < chartFrom)) continue;
      const title = m.title ?? '제목 없음';
      const last = out.at(-1);
      if (last && last.date === m.date && last.title === title) last.ids.push(m.id);
      else out.push({ key: m.id, date: m.date, title, ids: [m.id] });
    }
    return out;
  });

  function openEvent(id: string) {
    overlays.open('modal', { type: 'instrumentEvent', market, symbol, id });
  }
  const phone = $derived(viewport.narrow);
</script>

<div class="stack">
  <!-- 정민님 10-19 변경 4: 머리 줄 → 공시 · 뉴스 판정 수 한 줄 → 최근 창의 행(시각 · 종류 · 판정 · 제목). 전부 목록은 아래 접힘. -->
  <div class="head">
    <h3>공시·뉴스</h3>
    {#if win}<span class="note tnum" use:tip={`${win.from} ~ ${win.to} — 뉴스 판정의 최근 창과 같은 날들`}>최근 {win.days}일</span>{/if}
  </div>
  <p class="counts tnum" aria-label="공시 · 뉴스 판정 수">
    <span class="grp">
      <span class="k">공시</span>
      {#if dt && dt.good !== null}
        <span class="t-GOOD">호재 {dt.good}</span> · <span class="t-BAD">악재 {dt.bad}</span> · <span class="t-NEUTRAL">중립 {dt.neutral}</span>
      {:else}
        <span class="note" use:tip={dt?.blank_reason ?? '서버가 공시 판정 수(disclosures.tone_counts)를 내지 않음 — 이 판본 전 서버'}>판정 수 없음</span>
      {/if}
    </span>
    <span class="grp">
      <span class="k">뉴스</span>
      {#if act && act.recent.good !== null}
        <span class="t-GOOD">호재 {n(act.recent.good)}</span> · <span class="t-BAD">악재 {n(act.recent.bad)}</span> · <span class="t-NEUTRAL">중립 {n(act.recent.neutral)}</span>
        {#if act.tone}<b class="tone t-{act.tone}" use:tip={'최근 창의 뉴스 판정(서버) — 호재가 많으면 호재, 악재가 많으면 악재'}>{TONE_LABEL[act.tone]}</b>{/if}
      {:else}
        <span class="note" use:tip={act?.blank_reason ?? body.news_activity_blank_reason ?? '뉴스 판정 없음'}>판정 수 없음</span>
      {/if}
    </span>
  </p>
  {#if dt && ((dt.undated ?? 0) > 0 || (dt.unread ?? 0) > 0)}
    <p class="note">수에 넣지 않은 공시 — {[(dt.undated ?? 0) > 0 ? `날짜 없음 ${dt.undated}건` : null, (dt.unread ?? 0) > 0 ? `판정 없음 ${dt.unread}건(제목 · 서식 없음)` : null].filter(Boolean).join(' · ')}</p>
  {/if}
  {#if win && phone}
    <div class="plist">
      {#each recent as r (r.id)}
        <PhoneRow
          title={r.title ?? '제목 없음'}
          line={`${r.at ? kstHm(r.at, now.minute) : r.date ? tradeDay(r.date) : '—'} · ${r.type === 'DISCLOSURE' ? '공시' : '뉴스'}`}
          value={r.tone ? TONE_LABEL[r.tone] : '—'}
          valueTone={r.tone === 'GOOD' ? 'up' : r.tone === 'BAD' ? 'down' : null}
          note={r.tone ? null : '판정 없음'}
          label="{r.title ?? '제목 없음'} 열기"
          onopen={() => openEvent(r.id)}
        />
      {:else}
        <p class="note">최근 {win.days}일 공시 · 뉴스 없음</p>
      {/each}
    </div>
  {:else if win}
    <ul class="rows">
      {#each recent as r (r.id)}
        <li>
          <span class="tm tnum">{r.at ? kstHm(r.at, now.minute) : r.date ? tradeDay(r.date) : '—'}</span>
          <span class="kd">{r.type === 'DISCLOSURE' ? '공시' : '뉴스'}</span>
          {#if r.tone}
            <span class="tone t-{r.tone}" use:tip={r.tone_terms?.length ? `${r.type === 'DISCLOSURE' ? '러너 공시 규칙' : '제목 판정'} 말: ${r.tone_terms.join(' · ')}` : null}>{TONE_LABEL[r.tone]}</span>
          {:else}
            <span class="tone t-NEUTRAL" use:tip={r.type === 'DISCLOSURE' ? '판정 없음 — 러너 공시 규칙이 읽을 제목 · 서식이 없음' : '판정 없음 — 판정 기록이 없는 기사'}>—</span>
          {/if}
          <button type="button" class="ttl" onclick={() => openEvent(r.id)}>{r.title ?? '제목 없음'}</button>
        </li>
      {:else}
        <li class="note">최근 {win.days}일 공시 · 뉴스 없음</li>
      {/each}
    </ul>
  {/if}

  <details class="more" open={!win}>
    <summary>공시 전부 <span class="cnt tnum">{body.disclosures.total}건</span> — 위험도 · 차트 구간 · 요지</summary>
    <div class="part">
      <div class="filters">
        <Segmented
          label="기간"
          options={[
            { id: 'all', label: '전체' },
            { id: 'chart', label: `차트 구간 ${pinGroups.length}` },
          ]}
          value={span}
          onchange={(v: string) => (span = v === 'chart' ? 'chart' : 'all')}
        />
        {#if span === 'all' && risks.length > 2}
          <Segmented label="위험도" options={risks.map((r) => ({ id: r, label: r === 'ALL' ? '전부' : say('risk', r, r) }))} value={risk} onchange={(v: string) => (risk = v)} />
        {/if}
      </div>
      {#if span === 'chart'}
        <ol class="pins">
          {#each pinGroups as g (g.key)}
            <li>
              <span class="d tnum">{g.date.slice(5, 7)}.{g.date.slice(8, 10)}</span>
              <button type="button" onclick={() => openEvent(g.ids[0])}>{g.title}{#if g.ids.length > 1}<span class="n"> ×{g.ids.length}</span>{/if}</button>
            </li>
          {:else}
            <li class="note">차트 구간 안의 공시 없음</li>
          {/each}
        </ol>
        {#if chartFrom}<p class="note">차트 구간 = {chartFrom} 부터(받은 일봉) · 차트 위 공시 핀과 같은 목록</p>{/if}
      {:else if body.disclosures.total === 0}
        <p class="note" use:tip={body.disclosures.blank_reason}>공시 없음</p>
      {:else}
        <DisclosureList items={disclosures} {market} {symbol} />
      {/if}
    </div>
  </details>

  <details class="more" open={!win}>
    <summary>뉴스 전부 <span class="cnt tnum">{body.news.total}건</span>{#if act} — 그 앞 {act.base_days ?? '—'}일 · 일별 판정{/if}</summary>
    <div class="part">
      {#if act}
        <p class="tone-line tnum">
          <span>최근 {act.recent_days ?? '—'}일 호재 {n(act.recent.good)} · 악재 {n(act.recent.bad)} · 중립 {n(act.recent.neutral)}</span>
          <span class="note">그 앞 {act.base_days ?? '—'}일 호재 {n(act.base.good)} · 악재 {n(act.base.bad)} · 중립 {n(act.base.neutral)}</span>
        </p>
        {#if act.blank_reason}<p class="note">{act.blank_reason}</p>{/if}
        {#if act.daily.length}
          <div class="days" role="img" aria-label="일별 호재 · 악재 수">
            {#each act.daily as d (d.date)}
              <!-- 판정 수를 모르는 날(null)은 0 높이 막대가 아니라 빈 날 표지(G2-T3 L3). -->
              {#if d.good === null || d.bad === null}
                <span class="day unknown" use:tip={`${d.date} 판정 수 없음 — 그날 기사는 ${d.items ?? '—'}건, 호재 · 악재로 읽은 기록이 없음`}></span>
              {:else}
                <span class="day" use:tip={`${d.date} 호재 ${n(d.good)} · 악재 ${n(d.bad)} · 중립 ${n(d.neutral)}`}>
                  <i class="g" style:height="{(d.good / dayMax) * 100}%"></i>
                  <i class="b" style:height="{(d.bad / dayMax) * 100}%"></i>
                </span>
              {/if}
            {/each}
          </div>
        {/if}
      {:else if body.news_activity_blank_reason}
        <p class="note">뉴스 판정 없음 — {body.news_activity_blank_reason}</p>
      {/if}
      {#if body.news.note}<p class="note">{body.news.note}</p>{/if}
      {#each body.news.items as ev (ev.id)}
        <div class="row">
          {#if ev.tone}<span class="tone t-{ev.tone}" use:tip={ev.tone_terms?.length ? `판정 근거 말: ${ev.tone_terms.join(' · ')}` : null}>{TONE_LABEL[ev.tone]}</span>{/if}
          <EventItem event={ev} {market} {symbol} />
        </div>
      {:else}
        <p class="note" use:tip={body.news.blank_reason}>뉴스 없음{body.news.blank_reason ? ` — ${body.news.blank_reason}` : ''}</p>
      {/each}
    </div>
  </details>
</div>

<style>
  .stack {
    display: grid;
    gap: var(--sp-24);
  }

  .part {
    display: grid;
    gap: 6px;
    min-width: 0;
    padding-top: 8px;
  }

  .head {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 8px;
  }

  /* 공시 · 뉴스 두 묶음을 한 줄에 — 사이는 넓은 간격(공백 문자 아님). */
  .counts {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 40px;
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .grp {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 6px;
  }

  .k {
    color: var(--ink3);
  }

  .rows {
    display: grid;
    gap: 3px;
    font-size: var(--fs-13);
  }

  .rows li {
    display: grid;
    grid-template-columns: 6.2em 2.4em 2.4em minmax(0, 1fr);
    gap: 8px;
    align-items: baseline;
  }

  .tm,
  .kd {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .ttl {
    text-align: left;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .ttl:hover {
    text-decoration: underline;
  }

  .more {
    border-top: 1px solid var(--line);
    padding-top: 6px;
    min-width: 0;
  }

  .more > summary {
    cursor: pointer;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  h3 {
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
  }

  .cnt {
    margin-left: 4px;
    font-size: var(--fs-13);
    font-weight: 400;
    color: var(--ink3);
  }

  .filters {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 16px;
    margin-bottom: 8px;
  }

  .note {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .tone-line {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 10px;
    align-items: baseline;
    font-size: var(--fs-13);
    color: var(--ink2);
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

  .days {
    display: flex;
    gap: 2px;
    align-items: stretch;
    height: 36px;
  }

  .day {
    flex: 1 1 0;
    min-width: 3px;
    display: grid;
    grid-template-rows: 1fr 1fr;
  }

  .day.unknown {
    border-top: 1px dashed var(--ink3);
    border-bottom: 1px dashed var(--ink3);
    opacity: 0.6;
  }

  .day .g {
    align-self: end;
    background: var(--up);
    opacity: 0.7;
  }

  .day .b {
    align-self: start;
    background: var(--down);
    opacity: 0.7;
  }

  .row {
    display: flex;
    gap: 8px;
    align-items: baseline;
    min-width: 0;
  }

  .row > :global(:last-child) {
    flex: 1 1 auto;
    min-width: 0;
  }

  .pins {
    display: grid;
  }

  .pins li {
    display: flex;
    gap: 10px;
    align-items: baseline;
    padding: 6px 0;
    border-top: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  .d {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .n {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .pins button {
    text-align: left;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .pins button:hover {
    text-decoration: underline;
  }

  .plist {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    border-top: 1px solid var(--line);
  }

  @media (max-width: 760px) {
    h3 {
      font-size: 16px;
    }

    .counts {
      gap: 4px 24px;
      font-size: 14px;
    }

    .note,
    .tone,
    .n {
      font-size: 13px;
    }

    .more > summary {
      padding: 12px 0;
      font-size: 15px;
    }

    .cnt {
      font-size: 14px;
    }

    .tone-line {
      font-size: 14px;
    }

    .pins li {
      font-size: 15px;
    }

    .d {
      font-size: 13px;
    }
  }

  /* 손가락: 공시 줄 전체 높이를 누름 영역으로(40px 이상). */
  @media (pointer: coarse) {
    .pins li {
      align-items: center;
      padding: 0;
    }

    .pins button {
      flex: 1 1 auto;
      min-height: 40px;
    }
  }

  @media (max-width: 760px) {
    .pins button {
      min-height: 44px;
    }
  }
</style>
