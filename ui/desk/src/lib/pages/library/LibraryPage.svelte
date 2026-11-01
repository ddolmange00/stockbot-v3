<script lang="ts">
  /**
   * 자료실 — 2026-10-21 정보구조 v2(시안 V2Library): 옛 지도·자료실의 지식 + 자료실을 한 화면으로(정민님 "차이가 없다"). 찾기 하나 · 종류 하나 ·
   * 목록 하나(왼쪽) · 읽기 하나(오른쪽, 폰은 목록 아래). 원천 = §21 조회 모델 둘 — 리포트 `ui.report_library.v1`(atlasLibrary) · 지식
   * `ui.knowledge.v1`(atlasKnowledge). 두 주제의 행을 화면에서 한 목록으로 잇기만 한다(값 · 판정은 서버 그대로).
   * - 종류 = 서버 종류 그대로(리포트 docKind 셋 · 지식 knowledgeKind 셋, 건수 0 은 뺌).
   * - 순서 = 자료 날짜 최근순 — 리포트는 발간일, 지식은 원자료 날짜, 둘 다 없으면 등록 시각의 날짜(같은 날은 등록 시각 최근순).
   * - 목록은 60건씩(더 보기) — 리포트 · 지식 응답이 수백 건이어도 한 번에 다 그리지 않는다(§11 렉).
   * - 읽기 칸 = P-13 서랍과 같은 본문(LibraryItemBody). 행을 누르면 그 자리에서 읽고, 서랍(P-13)은 다른 페이지(브리핑 · 종목)에서 연다.
   * - 목록 제목 = 회사 이름(없으면 뜻 있는 PDF 제목 — `entry.ts`), PDF 첫 줄의 상투 문구 · 날짜 · 장식은 빼고 둘째 줄에(2026-10-26 정민님).
   * - "함께 볼 자료" = 같은 종목의 다른 자료(두 모델의 종목 칸으로 잇기만 한다 — 새 판정 없음). 없으면 그리지 않는다.
   * - 폰(≤ 760px, 정민님 10-26 "모바일은 … 조밀조밀 보여줄 필요가 없을거같다"): 목록 한 건 = 한 행(`PhoneRow` — 제목 | 날짜, 회색 줄 = 둘째 줄,
   *   날짜 아래 종류). 누르면 아래 시트에 읽기 칸 전부(종류 · 날짜 · 제목 · 둘째 줄 · 종목분석 · 본문 · 같은 종목 자료). 목록 아래 읽기 칸은 그리지 않는다.
   *   찾기 16px · 종류는 한 줄(넘치면 옆으로 민다) · 누르는 자리 44px.
   *   10-27 폰 문법(정민님 "저런느낌좋아" — 261건이 한 행씩 구분 없이 이어지던 것): 요약 = 숫자 칸 한 줄(`PhoneStats`), 목록 = 자료 날짜
   *   머리(`dateHead`) + 한 건 한 행(앞 원 · 제목 | 종류 — 날짜는 머리가 말함), 앞 12건 + [더 보기] 30건씩.
   */
  import type { KnowledgeData, KnowledgeItem, ReportLibraryData, ReportRecord } from '../../data/atlas';
  import { demandTopics, desk, retryTopic } from '../../data/client.svelte';
  import { currentError } from '../../data/protocol';
  import { kstDay, kstStamp } from '../../format';
  import ListCuts from '../../widgets/ListCuts.svelte';
  import { say } from '../../glossary';
  import { analysisPath } from '../../nav';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import Sheet from '../../shell/Sheet.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import Sparkline from '../../widgets/Sparkline.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import PageFrame from '../PageFrame.svelte';
  import { dateHead, reportHeadline } from './entry';
  import { leadOf } from '../auto/ledgerPhone';
  import PhoneHead from '../../widgets/PhoneHead.svelte';
  import { groupRunsBy, moreLabel, nextShown } from '../../widgets/phoneList';
  import PhoneMore from '../../widgets/PhoneMore.svelte';
  import PhoneStats, { type Stat } from '../../widgets/PhoneStats.svelte';
  import LibraryItemBody from './LibraryItemBody.svelte';

  let { tab }: { tab: string } = $props();

  $effect(() => demandTopics('library-page', ['atlasLibrary', 'atlasKnowledge']));

  interface Entry {
    key: string;
    source: 'library' | 'knowledge';
    /** 종류 칸 — 출처별 접두로 겹치지 않게(`library:COMPANY_REPORT`). */
    kind: string;
    kindLabel: string;
    /** 목록의 날짜 글자(YYYY-MM-DD) — 없으면 null. */
    date: string | null;
    /** 정렬 열쇠 — 날짜 + 등록 시각. */
    order: string;
    title: string;
    line: string | null;
    hay: string;
    record: ReportRecord | null;
    item: KnowledgeItem | null;
    symbol: { market: string; code: string } | null;
  }

  const lib = $derived<ReportLibraryData | null>(desk.atlasLibrary.env?.data ?? null);
  const kn = $derived<KnowledgeData | null>(desk.atlasKnowledge.env?.data ?? null);
  const libError = $derived(currentError(desk.atlasLibrary));
  const knError = $derived(currentError(desk.atlasKnowledge));

  const dayOf = (iso: string | null) => (iso ? iso.slice(0, 10) : null);

  const entries = $derived.by<Entry[]>(() => {
    const out: Entry[] = [];
    for (const r of lib?.items ?? []) {
      const date = r.published_date ?? dayOf(r.registered_at);
      const kindLabel = say('docKind', r.doc_kind);
      const head = reportHeadline(r, kindLabel);
      out.push({
        key: `library:${r.file_sha256}`,
        source: 'library',
        kind: `library:${r.doc_kind}`,
        kindLabel,
        date,
        order: `${date ?? ''}|${r.registered_at ?? ''}`,
        title: head.title,
        line: head.line,
        hay: [r.title, r.name, r.symbol, r.broker, r.source_file, r.opinion, r.summary?.thesis, ...(r.summary?.key_points ?? []), ...(r.summary?.keywords ?? [])]
          .filter(Boolean)
          .join(' ')
          .toLowerCase(),
        record: r,
        item: null,
        // 국장 리포트 — 자료실 행에 시장 칸이 없어 KR(P-13 서랍과 같은 규칙).
        symbol: r.symbol ? { market: 'KR', code: r.symbol } : null,
      });
    }
    for (const it of kn?.items ?? []) {
      const date = it.published_date ?? dayOf(it.registered_at);
      out.push({
        key: `knowledge:${it.item_id}`,
        source: 'knowledge',
        kind: `knowledge:${it.kind}`,
        kindLabel: say('knowledgeKind', it.kind),
        date,
        order: `${date ?? ''}|${it.registered_at ?? ''}`,
        title: it.title,
        line: [it.name ?? it.symbol, it.sector].filter(Boolean).join(' · ') || null,
        hay: [it.title, it.content, it.name, it.symbol, it.sector, it.source_file, ...it.tags].filter(Boolean).join(' ').toLowerCase(),
        record: null,
        item: it,
        symbol: it.symbol ? { market: it.market ?? 'KR', code: it.symbol } : null,
      });
    }
    return out.sort((a, b) => (a.order < b.order ? 1 : a.order > b.order ? -1 : 0));
  });

  /** 종류 — 서버 종류의 건수(0 은 뺌), 리포트 먼저 · 지식 다음. */
  const kinds = $derived.by(() => {
    const k: { id: string; label: string; total: number }[] = [];
    for (const [code, n] of Object.entries(lib?.counts ?? {})) if (n > 0) k.push({ id: `library:${code}`, label: say('docKind', code), total: n });
    for (const [code, n] of Object.entries(kn?.by_kind ?? {})) if (n > 0) k.push({ id: `knowledge:${code}`, label: say('knowledgeKind', code), total: n });
    return k;
  });

  let query = $state('');
  let kind = $state<string | null>(null);
  let picked = $state<string | null>(null);
  const STEP = 60;
  let limit = $state(STEP);
  /** 폰 — 앞 12건 + [더 보기] 30건씩(10-27 폰 문법: 한 구획 = 폰 한 화면). */
  const PFIRST = 12;
  const PSTEP = 30;
  let plimit = $state(PFIRST);
  /** 찾는 말 · 종류가 바뀌면 처음 줄 수부터. */
  function resetLimits() {
    limit = STEP;
    plimit = PFIRST;
  }

  const q = $derived(query.trim().toLowerCase());
  const matched = $derived(q ? entries.filter((e) => e.hay.includes(q)) : entries);
  const list = $derived(kind === null ? matched : matched.filter((e) => e.kind === kind));
  const countOf = (id: string | null) => (id === null ? matched.length : matched.filter((e) => e.kind === id).length);
  const sel = $derived(list.find((e) => e.key === picked) ?? list[0] ?? null);

  function pick(key: string) {
    picked = key;
  }

  const latest = $derived(entries.reduce<string | null>((a, e) => (e.date && (!a || e.date > a) ? e.date : a), null));
  /** 최근 7일(오늘 포함, KST 날짜) 동안 새로 등록된 지식 수 — 서버 등록 날짜별 증가분의 합. */
  const week = $derived.by(() => {
    if (!kn) return 0;
    const from = kstDay(now.minute - 6 * 86_400_000);
    return kn.growth.filter((g) => g.date >= from).reduce((a, g) => a + g.added, 0);
  });
  /** 같은 종목의 다른 자료(최근순, 6건). */
  const related = $derived(sel?.symbol ? entries.filter((e) => e.key !== sel.key && e.symbol?.code === sel.symbol?.code).slice(0, 6) : []);
  const nf = new Intl.NumberFormat('ko-KR');

  // ── 폰: 목록 행 · 읽기 시트 ──
  const phone = $derived(viewport.narrow);
  let readOpen = $state(false);
  /** 시트가 읽는 자료 — 거른 목록 밖(같은 종목 자료에서 고른 것)이어도 그대로. */
  const sheetSel = $derived(entries.find((e) => e.key === picked) ?? null);
  const sheetRelated = $derived(sheetSel?.symbol ? entries.filter((e) => e.key !== sheetSel.key && e.symbol?.code === sheetSel.symbol?.code).slice(0, 6) : []);
  const today = $derived(kstDay(now.minute));
  const pmore = $derived(moreLabel(list.length, plimit, PFIRST, '건'));
  /** 폰 숫자 칸 — 자료 · 리포트 · 지식(최근 7일 증가는 칸 툴팁), 처리 대기 PDF 가 있으면 넷째 칸. */
  const phoneStats = $derived.by<Stat[]>(() => {
    const out: Stat[] = [{ label: '자료', value: nf.format((lib?.count ?? 0) + (kn?.total ?? 0)), unit: '건' }];
    if (lib) out.push({ label: '리포트 · 전략', value: nf.format(lib.count) });
    if (kn) out.push({ label: '지식', value: nf.format(kn.total), hint: week > 0 ? `최근 7일 +${nf.format(week)}` : null });
    if (lib?.inbox.pending) out.push({ label: '처리 대기 PDF', value: nf.format(lib.inbox.pending) });
    return out;
  });
  function openRead(key: string) {
    picked = key;
    readOpen = true;
  }
  /** 시트 안에서 다른 자료를 고르면 시트 본문을 맨 위로. */
  function readAnother(key: string, from: HTMLElement) {
    picked = key;
    for (let el = from.parentElement; el; el = el.parentElement) {
      if (el.scrollHeight > el.clientHeight && getComputedStyle(el).overflowY === 'auto') {
        el.scrollTo({ top: 0 });
        break;
      }
    }
  }
</script>

{#snippet readHead()}<h2 class="sheet-h">{sheetSel?.title ?? '자료'}</h2>{/snippet}

<PageFrame page="library" {tab} tabHref={() => '/library'}>
  <div class="page">
    <!-- 요약(맨 위) — 두 모델의 건수 · 최근 날짜 · 받은 편지함 대기. 폰 = 숫자 칸 한 줄(10-27 폰 문법 — 최근 날짜는 목록의 첫 날짜 머리가 말한다). -->
    {#if phone && (lib || kn)}
      <PhoneStats stats={phoneStats} label="자료 건수" />
    {:else}
    <p class="sum">
      {#if lib || kn}
        <span>자료 <b class="m">{nf.format((lib?.count ?? 0) + (kn?.total ?? 0))}</b>건</span>
        {#if lib}<span class="part">리포트 · 전략 자료 <b class="m">{nf.format(lib.count)}</b></span>{/if}
        {#if kn}
          <span class="part">지식 <b class="m">{nf.format(kn.total)}</b>{#if week > 0} · 최근 7일 <b class="m">+{nf.format(week)}</b>{/if}</span>
          {#if kn.growth.length >= 3}<span class="spark" use:tip={kn.first_registered_at ? `${kstStamp(kn.first_registered_at, now.ms)}부터 지식 누적` : '지식 누적'}><Sparkline points={kn.growth.map((g) => [g.date, g.total] as const)} height={20} label="지식 누적 추이" /></span>{/if}
        {/if}
        {#if latest}<span class="part">최근 자료 <b class="m">{latest.slice(5)}</b></span>{/if}
        {#if lib?.inbox.pending}<span class="part">처리 대기 PDF <b class="m">{nf.format(lib.inbox.pending)}</b></span>{/if}
      {:else}
        <span class="part">자료 받는 중</span>
      {/if}
    </p>
    {/if}
    {#if lib && lib.status !== 'OK'}<Blank reason={lib.blank_reason} />{/if}
    {#if kn && kn.status !== 'OK'}<Blank reason={kn.blank_reason} />{/if}
    {#if libError}<ErrorState error={libError} pending={desk.atlasLibrary.kind === 'loading'} onretry={() => retryTopic('atlasLibrary')} compact />{/if}
    {#if knError}<ErrorState error={knError} pending={desk.atlasKnowledge.kind === 'loading'} onretry={() => retryTopic('atlasKnowledge')} compact />{/if}

    <div class="cols">
      <div class="left">
        <div class="find-row">
          <label class="srch">
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><circle cx="11" cy="11" r="7"></circle><path d="M20 20l-3.5-3.5"></path></svg>
            <input type="search" bind:value={query} oninput={resetLimits} placeholder="제목 · 내용 · 종목 · 증권사" aria-label="자료 찾기" />
          </label>
        </div>
        <div class="kinds" role="group" aria-label="종류">
          <button type="button" aria-pressed={kind === null} onclick={() => ((kind = null), resetLimits())}>전체 <span class="m c">{countOf(null)}</span></button>
          {#each kinds as k (k.id)}
            <button type="button" aria-pressed={kind === k.id} onclick={() => ((kind = k.id), resetLimits())}>{k.label} <span class="m c">{countOf(k.id)}</span></button>
          {/each}
        </div>

        <div class="list">
          {#if !lib && !kn && !libError && !knError}
            <SkLines lines={8} />
          {:else if phone}
            <!-- 폰(10-27 폰 문법): 자료 날짜 머리 + 한 건 한 행(앞 원 · 제목 | 종류), 앞 12건 + [더 보기] 30건씩. 날짜는 머리가 말한다. -->
            {#each groupRunsBy(list.slice(0, plimit), (e) => e.date ?? '') as day (day.key + day.items[0].key)}
              <PhoneHead level="group" title={dateHead(day.key || null, today)} aside={day.items.length > 1 ? `${day.items.length}건` : null} />
              {#each day.items as e (e.key)}
                <PhoneRow title={e.title} lead={leadOf(e.title, null)} line={e.line ?? e.kindLabel} note={e.line ? e.kindLabel : null} label="{e.title} 읽기" onopen={() => openRead(e.key)} />
              {/each}
            {/each}
            {#if list.length === 0}
              <p class="mu note">{entries.length ? '맞는 자료 없음 — 찾는 말이나 종류를 바꿔 보기' : '자료 없음'}</p>
            {/if}
            {#if pmore}<PhoneMore text={pmore} onclick={() => (plimit = nextShown(list.length, plimit, PFIRST, PSTEP))} />{/if}
          {:else}
            {#each list.slice(0, limit) as e (e.key)}
              <button type="button" class="it" aria-pressed={sel?.key === e.key} onclick={() => pick(e.key)}>
                <span class="mt"><span>{e.kindLabel}</span><span class="m">{e.date ?? '날짜 없음'}</span></span>
                <span class="tt">{e.title}</span>
                {#if e.line}<span class="ln">{e.line}</span>{/if}
              </button>
            {/each}
            {#if list.length === 0}
              <p class="mu note">{entries.length ? '맞는 자료 없음 — 찾는 말이나 종류를 바꿔 보기' : '자료 없음'}</p>
            {/if}
            {#if list.length > limit}
              <button type="button" class="more" onclick={() => (limit += STEP)}>더 보기 · {list.length - limit}건</button>
            {/if}
          {/if}
          {#if lib || kn || libError || knError}
            <ListCuts cuts={[...(lib?.cuts ?? []), ...(kn?.cuts ?? [])]} labels={{ items: '자료' }} />
            {#if (lib?.broken.length ?? 0) + (kn?.broken.length ?? 0) > 0}
              <details class="broken">
                <summary>읽지 못한 기록 {(lib?.broken.length ?? 0) + (kn?.broken.length ?? 0)}건 — 목록에서 뺌</summary>
                {#each [...(lib?.broken ?? []), ...(kn?.broken ?? [])] as b, i (i)}<p class="mu note">{b.reason}</p>{/each}
              </details>
            {/if}
          {/if}
        </div>
      </div>

      {#if !phone}
      <article class="rd" aria-label="읽기">
        {#if sel}
          <div class="rmeta">
            <span class="k">{sel.kindLabel}</span>
            {#if sel.date}<span class="m">{sel.date}</span>{/if}
          </div>
          <h2>{sel.title}</h2>
          {#if sel.line && sel.line !== sel.record?.summary?.thesis}<p class="sub">{sel.line}</p>{/if}
          {#if sel.symbol}
            <a class="goto" href={router.href(analysisPath(sel.symbol.market, sel.symbol.code))}>종목분석 →</a>
          {/if}
          <LibraryItemBody record={sel.record} item={sel.item} roomy />
          {#if related.length}
            <section class="rel" aria-label="함께 볼 자료">
              <h3>같은 종목 자료</h3>
              {#each related as e (e.key)}
                <button type="button" class="rel-it" onclick={() => pick(e.key)}><span class="m">{e.date ?? ''}</span> <span>{e.kindLabel}</span>{#if e.line} <span class="mu">· {e.line}</span>{/if}</button>
              {/each}
            </section>
          {/if}
        {:else if lib || kn}
          <p class="mu note">고른 자료 없음</p>
        {/if}
      </article>
      {/if}
    </div>
  </div>

  {#if phone && sheetSel}
    {@const e = sheetSel}
    <Sheet open={readOpen} onclose={() => (readOpen = false)} label="{e.title} 읽기" head={readHead}>
      <div class="sheet-b">
        <div class="rmeta">
          <span class="k">{e.kindLabel}</span>
          {#if e.date}<span class="m">{e.date}</span>{/if}
        </div>
        {#if e.line && e.line !== e.record?.summary?.thesis}<p class="sub">{e.line}</p>{/if}
        {#if e.symbol}
          <a class="goto" href={router.href(analysisPath(e.symbol.market, e.symbol.code))}>종목분석 →</a>
        {/if}
        <LibraryItemBody record={e.record} item={e.item} roomy />
        {#if sheetRelated.length}
          <section class="rel" aria-label="함께 볼 자료">
            <h3>같은 종목 자료</h3>
            {#each sheetRelated as r (r.key)}
              <button type="button" class="rel-it" onclick={(ev) => readAnother(r.key, ev.currentTarget)}><span class="m">{r.date ?? ''}</span> <span>{r.kindLabel}</span>{#if r.line} <span class="mu">· {r.line}</span>{/if}</button>
            {/each}
          </section>
        {/if}
      </div>
    </Sheet>
  {/if}
</PageFrame>

<style>
  .page {
    display: grid;
    gap: var(--sp-8);
    min-width: 0;
  }

  .sum {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 16px;
    margin: 0;
    padding: 4px 0 12px;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-16);
    font-weight: 500;
  }

  .sum .part {
    font-size: var(--fs-14);
    font-weight: 400;
    color: var(--ink2);
  }

  .sum b {
    font-weight: 500;
    color: var(--ink);
  }

  .spark {
    display: inline-block;
    width: 90px;
  }

  .m {
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
  }

  .mu {
    color: var(--ink3);
  }

  .note {
    font-size: var(--fs-13);
  }

  .cols {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    min-width: 0;
  }

  .left {
    flex: 1 1 380px;
    max-width: 480px;
    min-width: 0;
    padding: 16px 24px 24px 0;
    box-sizing: border-box;
  }

  .find-row {
    display: flex;
    gap: 8px;
    align-items: center;
  }

  .srch {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 8px;
    height: 38px;
    padding: 0 12px;
    border-radius: 8px;
    background: var(--s2);
    color: var(--ink3);
  }

  .srch input {
    flex: 1;
    min-width: 0;
    height: 36px;
    border: 0;
    background: transparent;
    outline: none;
    font: inherit;
    font-size: var(--fs-15);
    color: var(--ink);
  }

  .srch input::placeholder {
    color: var(--ink3);
  }

  .kinds {
    display: flex;
    flex-wrap: wrap;
    gap: 2px;
    margin-top: 10px;
    padding: 2px;
    border-radius: 8px;
    background: var(--s2);
  }

  .kinds button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 30px;
    padding: 0 10px;
    border: 0;
    border-radius: 6px;
    background: none;
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink2);
    cursor: pointer;
  }

  .kinds button[aria-pressed='true'] {
    background: var(--s1);
    color: var(--ink);
    font-weight: 600;
  }

  .kinds .c {
    font-size: var(--fs-12);
    font-weight: 400;
    color: var(--ink3);
  }

  .list {
    margin-top: 12px;
    border-top: 1px solid var(--line);
  }

  .it {
    display: grid;
    gap: 2px;
    width: 100%;
    padding: 10px;
    box-sizing: border-box;
    border: 0;
    border-bottom: 1px solid var(--line);
    border-radius: 4px;
    background: transparent;
    font: inherit;
    color: inherit;
    text-align: left;
    cursor: pointer;
  }

  .it:hover,
  .it[aria-pressed='true'] {
    background: var(--s2);
  }

  .it:focus-visible,
  .kinds button:focus-visible,
  .more:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  .it .mt {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .it .tt {
    font-size: var(--fs-15);
    font-weight: 500;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .it .ln {
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
    text-wrap: pretty;
  }

  .more {
    margin-top: 8px;
    padding: 6px 0;
    border: 0;
    background: none;
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink2);
    cursor: pointer;
  }

  .more:hover {
    color: var(--ink);
  }

  .broken {
    margin-top: 10px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .rd {
    flex: 999 1 560px;
    min-width: 0;
    align-self: flex-start;
    position: sticky;
    top: 16px;
    padding: 18px 0 32px 32px;
    border-left: 1px solid var(--line);
    box-sizing: border-box;
  }

  .rmeta {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .rmeta .k {
    color: var(--ink2);
  }

  .rd h2 {
    margin: 6px 0 8px;
    font-size: var(--fs-24);
    font-weight: 600;
    letter-spacing: -0.01em;
    line-height: 1.35;
    text-wrap: balance;
    overflow-wrap: anywhere;
  }

  .goto {
    display: inline-block;
    margin-bottom: 14px;
    font-size: var(--fs-13);
    color: var(--ink2);
    text-decoration: none;
  }

  .goto:hover {
    color: var(--pt);
  }

  .rd .sub {
    margin: -2px 0 10px;
    font-size: var(--fs-14);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .rel {
    display: grid;
    gap: 2px;
    margin-top: 28px;
    padding-top: 12px;
    border-top: 1px solid var(--line);
  }

  .rel h3 {
    margin: 0 0 4px;
    font-size: var(--fs-13);
    font-weight: 600;
  }

  .rel-it {
    padding: 6px 0;
    border: 0;
    border-bottom: 1px solid var(--line);
    background: none;
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink);
    text-align: left;
    cursor: pointer;
    overflow-wrap: anywhere;
  }

  .rel-it:hover {
    color: var(--pt);
  }

  @media (max-width: 760px) {
    .left {
      max-width: none;
      padding: 12px 0 24px;
    }

    .rd {
      position: static;
      padding-left: 0;
      border-left: 0;
      border-top: 1px solid var(--line);
    }

    .srch {
      height: 44px;
    }

    .srch input {
      height: 42px;
      font-size: 16px;
    }

    /* 종류 = 한 줄(넘치면 그 줄만 옆으로 민다) · 누르는 높이 44px. */
    .kinds {
      flex-wrap: nowrap;
      overflow-x: auto;
      scrollbar-width: none;
    }

    .kinds::-webkit-scrollbar {
      display: none;
    }

    .kinds button {
      flex: none;
      height: 44px;
      padding: 0 12px;
      font-size: 14px;
      white-space: nowrap;
    }

    .kinds .c {
      font-size: 13px;
    }

    .list {
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      margin-top: 8px;
    }

    .more {
      min-height: 44px;
      padding: 0;
      font-size: 14px;
      text-align: left;
    }

    /* 펼침 표지(▶)를 지키려고 list-item 그대로 — 높이만 44px. */
    .broken summary {
      min-height: 44px;
      padding: 12px 0;
      box-sizing: border-box;
      line-height: 20px;
    }

    .sheet-h {
      margin: 0;
      padding: 0 4px 4px;
      font-size: 18px;
      font-weight: 700;
      line-height: 1.35;
      color: var(--ink);
      overflow-wrap: anywhere;
    }

    .sheet-b {
      padding: 0 16px 24px;
    }

    .sheet-b .rmeta {
      font-size: 14px;
    }

    .sheet-b .sub {
      margin: 6px 0 10px;
      font-size: 15px;
      color: var(--ink2);
      overflow-wrap: anywhere;
    }

    .sheet-b .goto {
      display: inline-flex;
      align-items: center;
      min-height: 44px;
      margin-bottom: 4px;
      font-size: 15px;
    }

    .rel h3 {
      font-size: 15px;
    }

    .rel-it {
      min-height: 44px;
      padding: 10px 0;
      font-size: 14px;
    }
  }
</style>
