<script lang="ts">
  /**
   * 자료실 — 2026-10-21 정보구조 v2(시안 V2Library): 옛 지도·자료실의 지식 + 자료실을 한 화면으로(정민님 "차이가 없다"). 찾기 하나 · 종류 하나 ·
   * 목록 하나(왼쪽) · 읽기 하나(오른쪽, 폰은 목록 아래). 원천 = §21 조회 모델 둘 — 리포트 `ui.report_library.v1`(atlasLibrary) · 지식
   * `ui.knowledge.v1`(atlasKnowledge). 두 주제의 행을 화면에서 한 목록으로 잇기만 한다(값 · 판정은 서버 그대로).
   * - 종류 = 서버 종류 그대로(리포트 docKind 셋 · 지식 knowledgeKind 셋, 건수 0 은 뺌).
   * - 순서 = 자료 날짜 최근순 — 리포트는 발간일, 지식은 원자료 날짜, 둘 다 없으면 등록 시각의 날짜(같은 날은 등록 시각 최근순).
   * - 목록은 60건씩(더 보기) — 리포트 · 지식 응답이 수백 건이어도 한 번에 다 그리지 않는다(§11 렉).
   * - 읽기 칸 = P-13 서랍과 같은 본문(LibraryItemBody). 행을 누르면 그 자리에서 읽고, 서랍(P-13)은 다른 페이지(브리핑 · 종목)에서 연다.
   * - "함께 볼 자료"(시안)는 두 모델 모두 연결 칸이 없어 계약 공백.
   */
  import { NO_REASON, reasonText } from '../../blank';
  import type { KnowledgeData, KnowledgeItem, ReportLibraryData, ReportRecord } from '../../data/atlas';
  import { demandTopics, desk, retryTopic } from '../../data/client.svelte';
  import { currentError } from '../../data/protocol';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { analysisPath } from '../../nav';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Sparkline from '../../widgets/Sparkline.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import PageFrame from '../PageFrame.svelte';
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
      const who = [r.name ?? r.symbol, r.broker].filter(Boolean).join(' · ');
      out.push({
        key: `library:${r.file_sha256}`,
        source: 'library',
        kind: `library:${r.doc_kind}`,
        kindLabel: say('docKind', r.doc_kind),
        date,
        order: `${date ?? ''}|${r.registered_at ?? ''}`,
        title: r.title ?? r.source_file,
        line: r.summary?.thesis ?? (who || null),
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

  const q = $derived(query.trim().toLowerCase());
  const matched = $derived(q ? entries.filter((e) => e.hay.includes(q)) : entries);
  const list = $derived(kind === null ? matched : matched.filter((e) => e.kind === kind));
  const countOf = (id: string | null) => (id === null ? matched.length : matched.filter((e) => e.kind === id).length);
  const sel = $derived(list.find((e) => e.key === picked) ?? list[0] ?? null);

  function pick(key: string) {
    picked = key;
  }

  const latest = $derived(entries.reduce<string | null>((a, e) => (e.date && (!a || e.date > a) ? e.date : a), null));
  const week = $derived(kn ? kn.growth.slice(-7).reduce((a, g) => a + g.added, 0) : 0);
  const nf = new Intl.NumberFormat('ko-KR');
</script>

<PageFrame page="library" {tab} tabHref={() => '/library'}>
  <!-- 두 모델에 없는 칸(옛 지식 · 자료실 탭이 등록하던 공백 그대로 + 시안 '함께 볼 자료') -->
  {#if kn}
    <ContractGap field="학습(사후 판정)" reason={reasonText(kn.learning_blank_reason)} />
    <ContractGap field="지식 › 안 읽은 기록 · 모두 읽음" reason="ui.knowledge.v1 에 읽음 상태 칸 없음" />
    <ContractGap field="지식 › 종류별 성장 추이" reason="ui.knowledge.v1 growth = 전체 누적만(종류별 일 계열 없음)" />
  {/if}
  {#if lib}
    <ContractGap field="자료실 › 쪽 수 · 색인 상태" reason="ui.report_library.v1 = 본문 글자 수만(쪽 수·색인 진행 칸 없음)" />
    <ContractGap field="자료실 › 시장(국장·미장) 구분" reason="ui.report_library.v1 리포트 행에 시장 칸 없음" />
  {/if}
  <ContractGap field="자료실 › 함께 볼 자료" reason="ui.report_library.v1 · ui.knowledge.v1 에 자료 사이 연결 칸 없음" />

  <div class="page">
    <!-- 요약(맨 위) — 두 모델의 건수 · 최근 날짜 · 받은 편지함 대기 -->
    <p class="sum">
      {#if lib || kn}
        <span>자료 <b class="m">{nf.format((lib?.count ?? 0) + (kn?.total ?? 0))}</b>건</span>
        {#if lib}<span class="part">리포트 · 전략 자료 <b class="m">{nf.format(lib.count)}</b></span>{/if}
        {#if kn}
          <span class="part">지식 <b class="m">{nf.format(kn.total)}</b>{#if kn.growth.length} · 최근 7등록일 <b class="m">+{nf.format(week)}</b>{/if}</span>
          {#if kn.growth.length > 1}<span class="spark" use:tip={kn.first_registered_at ? `${kstStamp(kn.first_registered_at, now.ms)}부터 지식 누적` : '지식 누적'}><Sparkline points={kn.growth.map((g) => [g.date, g.total] as const)} height={20} label="지식 누적 추이" /></span>{/if}
        {/if}
        {#if latest}<span class="part">최근 자료 <b class="m">{latest.slice(5)}</b></span>{/if}
        {#if lib}<span class="part" use:tip={lib.inbox.blank_reason ?? `폴더 ${lib.inbox.path}`}>받은 편지함 대기 <b class="m">{lib.inbox.pending ?? reasonText(lib.inbox.blank_reason)}</b></span>{/if}
      {:else}
        <span class="part">자료 받는 중</span>
      {/if}
    </p>
    {#if lib && lib.status !== 'OK'}<Blank reason={lib.blank_reason} />{/if}
    {#if kn && kn.status !== 'OK'}<Blank reason={kn.blank_reason} />{/if}
    {#if libError}<ErrorState error={libError} pending={desk.atlasLibrary.kind === 'loading'} onretry={() => retryTopic('atlasLibrary')} compact />{/if}
    {#if knError}<ErrorState error={knError} pending={desk.atlasKnowledge.kind === 'loading'} onretry={() => retryTopic('atlasKnowledge')} compact />{/if}

    <div class="cols">
      <div class="left">
        <div class="find-row">
          <label class="srch">
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><circle cx="11" cy="11" r="7"></circle><path d="M20 20l-3.5-3.5"></path></svg>
            <input type="search" bind:value={query} oninput={() => (limit = STEP)} placeholder="제목 · 내용 · 종목 · 증권사" aria-label="자료 찾기" />
          </label>
          {#if lib}
            <button type="button" class="up-btn" aria-disabled="true" use:tip={`업로드 쓰기 경로 없음 — 받은 편지함 폴더(${lib.inbox.path})에 PDF 를 넣으면 리포트 처리 생산자가 돌 때 처리`}>
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M12 16V4M7 9l5-5 5 5M5 20h14"></path></svg>PDF 올리기
            </button>
          {/if}
        </div>
        <div class="kinds" role="group" aria-label="종류">
          <button type="button" aria-pressed={kind === null} onclick={() => ((kind = null), (limit = STEP))}>전체 <span class="m c">{countOf(null)}</span></button>
          {#each kinds as k (k.id)}
            <button type="button" aria-pressed={kind === k.id} onclick={() => ((kind = k.id), (limit = STEP))}>{k.label} <span class="m c">{countOf(k.id)}</span></button>
          {/each}
        </div>

        <div class="list">
          {#if !lib && !kn && !libError && !knError}
            <SkLines lines={8} />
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
            {#each [...(lib?.cuts ?? []), ...(kn?.cuts ?? [])] as c, i (i)}<p class="mu note">{c.list === 'items' ? '' : `${c.list} `}전체 {c.total_count ?? `(${NO_REASON})`} 중 {c.shown}건 — 응답 상한</p>{/each}
            {#if (lib?.broken.length ?? 0) + (kn?.broken.length ?? 0) > 0}
              <details class="broken">
                <summary>읽지 못한 기록 {(lib?.broken.length ?? 0) + (kn?.broken.length ?? 0)}건 — 목록에서 뺌</summary>
                {#each [...(lib?.broken ?? []), ...(kn?.broken ?? [])] as b, i (i)}<p class="mu note">{b.file ?? '폴더'}: {b.reason}</p>{/each}
              </details>
            {/if}
          {/if}
        </div>
      </div>

      <article class="rd" aria-label="읽기">
        {#if sel}
          <div class="rmeta">
            <span class="k">{sel.kindLabel}</span>
            {#if sel.date}<span>자료 <span class="m">{sel.date}</span></span>{/if}
            {#if sel.record?.registered_at ?? sel.item?.registered_at}<span>등록 <span class="m">{kstStamp((sel.record?.registered_at ?? sel.item?.registered_at)!, now.ms)}</span></span>{/if}
            <span>{sel.source === 'library' ? '리포트 · 전략 자료' : '지식'}</span>
          </div>
          <h2>{sel.title}</h2>
          {#if sel.symbol}
            <a class="goto" href={router.href(analysisPath(sel.symbol.market, sel.symbol.code))}>종목분석 →</a>
          {/if}
          <LibraryItemBody record={sel.record} item={sel.item} roomy />
          <p class="rel">함께 볼 자료 — 두 모델에 자료 사이 연결 칸 없음</p>
        {:else if lib || kn}
          <p class="mu note">고른 자료 없음</p>
        {/if}
      </article>
    </div>
  </div>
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

  .up-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 38px;
    padding: 0 10px;
    border: 0;
    border-radius: 8px;
    background: none;
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink3);
    white-space: nowrap;
    cursor: not-allowed;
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

  .rel {
    margin-top: 28px;
    padding-top: 12px;
    border-top: 1px solid var(--line);
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  @media (max-width: 760px) {
    .left {
      max-width: none;
      padding-right: 0;
    }

    .rd {
      position: static;
      padding-left: 0;
      border-left: 0;
      border-top: 1px solid var(--line);
    }
  }
</style>
