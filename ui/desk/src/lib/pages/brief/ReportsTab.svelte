<script lang="ts">
  import { say } from '../../glossary';
  /**
   * 세션 리포트(§5.1 · §15) — 색인(ui.session_report_index.v1) → 날짜·종류(장전 · 장중 · 장마감)·차수 선택 → 본문
   * (ui.session_report.v1: 구획마다 사실 목록. 목록 값은 50행 + "전체 〈n〉 중 50", 나머지는 [더보기]로 facts 페이지 50행씩).
   * 사실 값은 목적형으로 그린다(ReportFactView — 시장 폭 = 보드별 막대·추세, 지수 = 이름·현재값·등락, 섹터 = RS 막대, 수급 = 표,
   * 변동 = 시각·종목·전이·사유). 모르는 사실은 구조 렌더러(ValueView)로 원문을 보인다(2026-09-27 대표님 "api 값이 그대로 노출").
   * 옆 칸 = AI 보조 해설(ui.briefing.v1 session_summary) — 이 리포트 옆에 붙일지는 서버 판정(본문 `ai.available`).
   * 날짜 목록은 색인이 준다(브라우저 달력으로 만들지 않음). 읽는 중에 새 리포트가 와도 읽던 리포트를 유지한다(reports.ts).
   */
  import { untrack } from 'svelte';
  import { desk, requestFacts, requestReport } from '../../data/client.svelte';
  import { REPORT_KINDS, type ReportFact, type ReportKind, type SessionReportData, type SessionReportEnvelope } from '../../data/briefing';
  import { currentError, type FetchError } from '../../data/protocol';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import type { BriefMarket } from '../../router.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkKeyValues from '../../widgets/skeleton/SkKeyValues.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import Mark from '../../widgets/state/Mark.svelte';
  import StaleChip from '../../widgets/state/StaleChip.svelte';
  import Region from './Region.svelte';
  import RowDefects from './RowDefects.svelte';
  import TopicBody from './TopicBody.svelte';
  import {
    FactsBook,
    aiVerdict,
    factKey,
    hasMore,
    nextFactsRequest,
    refusalReason,
    resolveReportView,
    shownCount,
    type FactsSlot,
    type ReportPick,
    type ReportPin,
  } from './reports';
  import ReportFactView from './ReportFactView.svelte';
  import { entriesText } from './view';
  import { missingCapabilities } from '../analysis/view';

  /** `kind` = 브리핑 · 오늘의 단계(장전 · 장중 · 장마감)가 고른 리포트 종류 — 바뀔 때마다 그 종류로 맞춘다(안에서 다시 고를 수 있다). */
  let { market, kind = null }: { market: BriefMarket; kind?: ReportKind | null } = $props();

  const KIND_LABEL: Record<ReportKind, string> = { PREMARKET: '장전', INTRADAY: '장중', POSTMARKET: '장마감' };
  const KINDS = REPORT_KINDS.map((id) => ({ id, label: KIND_LABEL[id] }));
  const SECTIONS = [0, 1];
  const FACTS: readonly null[] = [null, null, null, null, null, null];

  const index = $derived(desk.sessionReports);
  const briefing = $derived(desk.briefing);
  const dates = $derived(index.env?.data.dates ?? []);
  const indexFailed = $derived(index.env === null && currentError(index) !== null);

  let pick = $state<ReportPick>({ date: null, kind: null, sequence: null });
  $effect(() => {
    const k = kind;
    if (k !== null) pick = { date: untrack(() => pick.date), kind: k, sequence: null };
  });
  /** 마지막으로 본문을 받아 읽고 있는 리포트 — 새 리포트가 와도 이것을 유지한다. */
  let pin = $state<ReportPin | null>(null);

  const view = $derived(resolveReportView(dates, pick, pin, briefing.env?.data.reports.session_date ?? null));
  // 본문 요청은 이 세 원시 값에만 기대다 — `view` 는 다시 계산될 때마다 새 객체라 그대로 읽으면 같은 값에도 다시 요청한다.
  const vDate = $derived(view.date);
  const vKind = $derived(view.kind);
  const vSeq = $derived(view.sequence);
  const seqs = $derived(view.entry ? view.entry.kinds[view.kind] : []);
  /** 생산자 리포트 상태(ui.briefing.v1 reports.kinds — 그 종류가 색인에 없을 때 보인다). */
  const producer = $derived(briefing.env?.data.reports ?? null);

  type Body = { kind: 'idle' } | { kind: 'loading' } | { kind: 'ready'; env: SessionReportEnvelope } | { kind: 'error'; error: FetchError };
  let body = $state.raw<Body>({ kind: 'idle' });
  let reload = $state(0);

  const book = new FactsBook();
  /** [더보기]로 받은 값(본문마다 새로) — 바뀔 때마다 새 Map 이라 참조만 본다. */
  let slots = $state.raw<ReadonlyMap<string, FactsSlot>>(book.slots);

  $effect(() => {
    const d = vDate;
    const k = vKind;
    const s = vSeq;
    void reload;
    // 본문이 바뀌면 [더보기] 상태를 비우고 토큰을 올린다 — 그 전에 나간 facts 응답은 버려진다.
    book.reset();
    slots = book.slots;
    if (d === null || s === null) {
      body = { kind: 'idle' };
      return;
    }
    let live = true;
    body = { kind: 'loading' };
    requestReport({ date: d, kind: k, sequence: s }).then((outcome) => {
      if (!live) return;
      if (outcome.kind === 'ready') {
        body = { kind: 'ready', env: outcome.env };
        const r = outcome.env.data;
        const next = { date: r?.session_date ?? d, kind: r?.kind ?? k, sequence: r?.sequence ?? s };
        // 같은 리포트면 그대로 둔다(고정 값이 바뀌지 않으면 다시 계산할 것이 없다).
        if (!pin || pin.date !== next.date || pin.kind !== next.kind || pin.sequence !== next.sequence) pin = next;
      } else {
        body = { kind: 'error', error: outcome.error };
      }
    });
    return () => {
      live = false;
    };
  });

  async function loadMore(section: string, fact: ReportFact, report: SessionReportData) {
    const key = factKey(section, fact.label);
    const req = nextFactsRequest(report, section, fact, book.get(key));
    if (req === null) return;
    const token = book.begin(key);
    slots = book.slots;
    if (token === null) return;
    const outcome = await requestFacts(req);
    const settled =
      outcome.kind === 'error'
        ? book.settle(key, token, req, { kind: 'error', error: outcome.error })
        : book.settle(key, token, req, { kind: 'ready', data: outcome.env.data, refusal: refusalReason(outcome.env.source.files) });
    if (settled) slots = book.slots;
  }

  function pickDate(value: string) {
    pick = { date: value, kind: null, sequence: null };
  }

  const report = $derived(body.kind === 'ready' ? body.env.data : null);
  const ai = $derived(aiVerdict(report));
  const errors = $derived(index.env?.data.errors ?? []);
  /** 색인 알림 수 = 읽지 못한 파일 + 형식 결함 행 + 잘린 목록. */
  const indexNotes = $derived(errors.length + (index.env?.data.row_defects.length ?? 0) + (index.env?.data.list_cuts.length ?? 0));
  let showNotes = $state(false);
</script>

<div class="reports">
  <div class="bar">
    <label class="date">
      <span class="k">날짜</span>
      {#if dates.length}
        <select value={view.date ?? ''} onchange={(e) => pickDate((e.currentTarget as HTMLSelectElement).value)}>
          {#each dates as d (d.session_date)}
            <option value={d.session_date}>{d.session_date}{d.non_trading ? ' (휴장)' : ''}</option>
          {/each}
        </select>
      {:else if indexFailed}
        <span class="pick">—</span>
      {:else}
        <span class="pick" aria-hidden="true"><Skeleton width="84px" height="12px" /></span>
      {/if}
    </label>
    {#if kind === null}<Segmented label="리포트 종류" options={KINDS} value={view.kind} onchange={(k) => (pick = { date: view.date, kind: k, sequence: null })} />{/if}
    <!-- 차수 칸은 늘 자리를 잡는다(차수가 하나 이하면 고를 것이 없어 잠김) — 색인이 온 뒤 막대 줄바꿈이 바뀌지 않는다(CLS 0). -->
    <label class="date">
      <span class="k">차수</span>
      <select
        class="seq"
        value={String(view.sequence ?? '')}
        disabled={seqs.length <= 1}
        onchange={(e) => (pick = { date: view.date, kind: view.kind, sequence: Number((e.currentTarget as HTMLSelectElement).value) })}
      >
        {#each seqs as s (s.sequence)}
          <option value={String(s.sequence)}>{s.sequence}{s.data_cutoff ? ` · ${kstStamp(s.data_cutoff, now.ms)}` : ''}</option>
        {:else}
          <option value="">—</option>
        {/each}
      </select>
    </label>
    <!-- 색인 알림(파일 오류 · 형식 결함 · 잘림)은 이 줄 안의 단추로만 — 목록은 누를 때 아래에 펼친다(값 도착으로 아래가 밀리지 않게). -->
    <span class="meta">
      {#if view.newer !== null}
        <button type="button" class="newer" onclick={() => (pick = { date: view.date, kind: view.kind, sequence: view.newer })}>
          새 차수 {view.newer} 도착 — 최신 보기
        </button>
      {/if}
      {#if index.env}
        <span class="idx">색인 {dates.length}일</span>
        {#if indexNotes > 0}
          <button type="button" class="errs-toggle" aria-expanded={showNotes} onclick={() => (showNotes = !showNotes)}>
            색인 알림 {indexNotes}건{showNotes ? ' — 접기' : ''}
          </button>
        {/if}
      {/if}
    </span>
  </div>

  {#if showNotes && index.env}
    <div class="errs">
      {#if errors.length}
        <p>색인이 읽지 못한 리포트 파일 {errors.length}건</p>
        <ul>
          {#each errors as e, i (i)}<li class="mono">{entriesText(e, 200)}</li>{/each}
        </ul>
      {/if}
      <RowDefects defects={index.env.data.row_defects} cuts={index.env.data.list_cuts} />
    </div>
  {/if}

  {#if market !== 'KR'}
    <p class="note">미장 세션 리포트는 아직 없음 — 국장 리포트만</p>
  {/if}

  <div class="cols">
    <section aria-labelledby="rep-body">
      <h2 id="rep-body" class="h">리포트 · {KIND_LABEL[view.kind]}{view.date ? ` · ${view.date}` : ''}{view.sequence !== null ? ` · ${view.sequence}차` : ''}</h2>
      <Region minHeight="calc({SECTIONS.length} * (20px + 8px + var(--kv-row-h) * {FACTS.length}) + {SECTIONS.length - 1} * 16px)">
        <TopicBody state={index} topic="sessionReports">
          {#snippet skeleton()}{@render sectionsSkeleton()}{/snippet}
          {#snippet children(_env)}
            {#if view.date === null}
              <p class="none">색인에 날짜 없음</p>
            {:else if view.sequence === null}
              {@render noReport(view.date, view.kind)}
            {:else if body.kind === 'loading' || body.kind === 'idle'}
              {@render sectionsSkeleton()}
            {:else if body.kind === 'error'}
              <ErrorState error={body.error} onretry={() => reload++} />
            {:else if body.env.data === null}
              <Blank reason={refusalReason(body.env.source.files)} compact />
            {:else}
              {@const r = body.env.data}
              {#if r.sections.length === 0}
                <Blank reason={r.blank_reason} compact />
              {/if}
              <RowDefects defects={r.row_defects} />
              <!-- 리포트가 바뀌면 값 렌더러의 펼침 상태를 새로 시작한다. -->
              {#key `${r.session_date}|${r.kind}|${r.sequence}`}
              <div class="sections">
                {#each r.sections as s, si (si)}
                  <div class="section">
                    <p class="sname">
                      <b>{say('reportKey', s.name, s.name)}</b>
                      {#if s.health && s.health !== 'VALID'}<span class="health">{say('status', s.health, s.health)}</span>{/if}
                      {#if s.missing_capabilities.length}<Mark tone="muted" text="빠진 능력 {s.missing_capabilities.length}" label="빠진 능력" reason={missingCapabilities(s.missing_capabilities).map((c) => c.label).join(' · ')} />{/if}
                    </p>
                    {#if s.facts.length === 0 && !s.health}<p class="none">없음</p>{/if}
                    <div class="facts">
                      {#each s.facts as f, fi (fi)}
                        {@const slot = slots.get(factKey(s.name, f.label)) ?? null}
                        <div class="fact">
                          {#if s.facts.length > 1}<p class="fl">{say('reportKey', f.label, f.label)}</p>{/if}
                          <div>
                            {#if Array.isArray(f.value)}
                              <!-- 목록 = 받은 50행 + [더보기]로 받은 행을 이어 붙인 한 값. -->
                              <div class="fv" class:long={s.name.endsWith("_changes") && f.value.length + (slot?.values.length ?? 0) > 12}><ReportFactView section={s.name} label={f.label} value={[...f.value, ...(slot?.values ?? [])]} reportDate={r.session_date} /></div>
                              {#if hasMore(f, slot) || f.truncated || (f.total_count !== null && f.total_count > shownCount(f, slot))}
                                <p class="count">
                                  전체 {slot?.total ?? f.total_count ?? '—'} 중 {shownCount(f, slot)}
                                  {#if hasMore(f, slot)}
                                    <button type="button" class="more" disabled={slot?.loading} onclick={() => loadMore(s.name, f, r)}>
                                      {slot?.loading ? '받는 중' : '더보기'}
                                    </button>
                                  {/if}
                                </p>
                              {/if}
                              {#if slot?.error}<ErrorState error={slot.error} compact onretry={() => loadMore(s.name, f, r)} />{/if}
                              {#if slot?.refusal}<Blank reason={slot.refusal} compact />{/if}
                            {:else}
                              <ReportFactView section={s.name} label={f.label} value={f.value} reportDate={r.session_date} />
                            {/if}
                          </div>
                        </div>
                      {/each}
                    </div>
                  </div>
                {/each}
              </div>
              {/key}
            {/if}
          {/snippet}
        </TopicBody>
      </Region>
    </section>
    <section aria-labelledby="rep-ai">
      <h2 id="rep-ai" class="h">AI 보조 해설</h2>
      <Region minHeight="calc(var(--kv-row-h) * 3 + 12px + var(--line-row-h) * 8)">
        <TopicBody state={briefing} topic="briefing">
          {#snippet skeleton()}{@render aiSkeleton()}{/snippet}
          {#snippet children(env)}
            {@const s = env.data.session_summary}
            {#if body.kind === 'loading' || (body.kind === 'idle' && view.sequence !== null)}
              {@render aiSkeleton()}
            {:else}
              <div class="stack">
                <dl class="kv">
                  <div><dt>모델</dt><dd class="mono">{s.ai?.model ?? '—'}</dd></div>
                  <div><dt>생성 시각</dt><dd class="tnum">{s.ai?.generated_at ? kstStamp(s.ai.generated_at, now.ms) : '—'}</dd></div>
                  <div>
                    <dt>상태</dt>
                    <dd>
                      {#if s.status === 'STALE'}<StaleChip asOf={s.ai?.generated_at ?? null} />{:else}{s.status ? say('status', s.status, s.status) : `판정 없음${s.blank_reason ? ` — ${s.blank_reason}` : ''}`}{/if}
                    </dd>
                  </div>
                </dl>
                {#if !ai.show}
                  {#if ai.server}<Blank reason={ai.reason} compact />{:else}<p class="none">{ai.reason}</p>{/if}
                {:else if s.status === 'MISSING'}
                  <Blank reason={s.blank_reason} compact />
                {:else}
                  {#each [s.market_thesis, s.us_impact_on_kr, s.flow_summary, s.caveats] as t, i (i)}
                    {#if t}<p class="para">{t}</p>{/if}
                  {/each}
                {/if}
              </div>
            {/if}
          {/snippet}
        </TopicBody>
      </Region>
    </section>
  </div>
</div>

{#snippet noReport(date: string, kind: ReportKind)}
  {@const ks = producer?.kinds[kind] ?? null}
  <div class="noreport">
    <p class="none">{date} {KIND_LABEL[kind]} 리포트 없음(색인 0건)</p>
    {#if producer?.blank_reason}
      <Blank reason={producer.blank_reason} compact />
    {:else if ks}
      <p class="none" use:tip={producer?.session_date ? `생산자 상태는 기준일 ${producer.session_date} 기준` : null}>
        생산자 {KIND_LABEL[kind]} 상태 <b class="mono">{ks.status ?? '—'}</b> · 항목 {ks.item_count ?? '—'}
        · 마지막 성공 {ks.last_successful_session_date ?? '—'}{ks.last_successful_at ? ` (${kstStamp(ks.last_successful_at, now.ms)})` : ''}
        {#if producer?.session_date}· 기준일 {producer.session_date}{/if}
      </p>
    {:else if producer}
      <p class="none">생산자 {KIND_LABEL[kind]} 상태 없음(reports.kinds.{kind} 없음)</p>
    {/if}
  </div>
{/snippet}

{#snippet sectionsSkeleton()}
  <div class="sections">
    {#each SECTIONS as s (s)}
      <div class="section">
        <p class="sname" aria-hidden="true"><Skeleton width={s ? '96px' : '128px'} height="14px" /></p>
        <SkKeyValues labels={FACTS} />
      </div>
    {/each}
  </div>
{/snippet}

{#snippet aiSkeleton()}
  <div class="stack">
    <SkKeyValues labels={['모델', '생성 시각', '상태']} />
    <SkLines lines={8} />
  </div>
{/snippet}

<style>
  .reports {
    display: grid;
    gap: 16px;
    min-width: 0;
  }

  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 20px;
  }

  .date {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  /* 날짜·차수 칸 폭 고정 — 골격 · 값 · 잠김 어느 때나 같은 폭이라 막대 줄바꿈이 데이터와 무관하다. */
  select,
  .pick {
    width: 136px;
    height: 28px;
    border-radius: var(--r-ctl);
  }

  select {
    padding: 0 8px;
    font: inherit;
    font-size: 12.5px;
    color: var(--ink);
    background: var(--s1);
    border: 1px solid var(--line2);
  }

  select.seq {
    width: 176px;
  }

  select:disabled {
    color: var(--ink3);
    opacity: 1;
  }

  .pick {
    display: inline-flex;
    align-items: center;
    padding: 0 10px;
    border: 1px dashed var(--line2);
  }

  .k,
  .meta,
  .note,
  .none {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  /* 기준 폭 고정 — 색인 문구·새 차수 알림이 길면 줄을 바꾼다(말줄임 금지). */
  .meta {
    flex: 1 1 200px;
    min-width: 0;
    min-height: 22px;
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 4px 8px;
  }

  .newer {
    min-width: 0;
    min-height: 22px;
    padding: 0 8px;
    font-size: var(--fs-12);
    color: var(--ink);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
  }

  .errs {
    display: grid;
    gap: 4px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .idx {
    flex: none;
  }

  .errs-toggle {
    flex: none;
    height: 22px;
    padding: 0 8px;
    font-size: var(--fs-12);
    color: var(--ink);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
  }

  .errs ul {
    display: grid;
    gap: 2px;
    margin-top: 6px;
    overflow-wrap: anywhere;
  }

  .cols {
    display: grid;
    grid-template-columns: minmax(0, 7fr) minmax(0, 5fr);
    gap: var(--gutter);
    align-items: start;
  }

  .h {
    margin-bottom: 6px;
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink3);
  }

  .sections {
    display: grid;
    gap: 16px;
  }

  .section {
    display: grid;
    gap: 8px;
  }

  .sname {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 8px;
    min-height: 20px;
    font-size: var(--fs-14);
  }

  .sname b {
    font-weight: 600;
    color: var(--ink);
  }

  .health {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .facts {
    display: grid;
    gap: 14px;
    min-width: 0;
  }

  .fact {
    display: grid;
    gap: 6px;
    min-width: 0;
  }

  .fl {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .kv {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    column-gap: 12px;
    margin: 0;
  }

  .kv > div {
    display: contents;
  }

  dt,
  dd {
    padding: 4px 0;
    min-height: var(--kv-row-h);
    font-size: var(--fs-13);
    border-bottom: 1px solid var(--line);
  }

  dt {
    color: var(--ink3);
  }

  dd {
    margin: 0;
    min-width: 0;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  /* 긴 목록(변동 기록)만 높이를 묶는다(안에서 세로 스크롤 — 아래 구획이 밀리지 않는다). 가로로는 밀지 않는다. */
  .fv {
    min-width: 0;
  }

  .fv.long {
    max-height: 360px;
    overflow-y: auto;
    overflow-x: hidden;
  }

  .count {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 4px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .more {
    padding: 1px 8px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    color: var(--ink);
  }

  .noreport {
    display: grid;
    gap: 6px;
  }

  .noreport b {
    color: var(--ink2);
  }

  .stack {
    display: grid;
    gap: 12px;
  }

  .para {
    font-size: var(--fs-14);
    line-height: 1.6;
    color: var(--ink);
  }

  @media (max-width: 1100px) {
    .cols {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  @media (max-width: 760px) {
    .meta {
      justify-content: flex-start;
    }

  }
</style>
