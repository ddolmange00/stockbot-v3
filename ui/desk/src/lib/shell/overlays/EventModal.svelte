<script lang="ts">
  import { say, term } from '../../glossary';
  /**
   * P-06 이벤트 모달(§6 · §15) — 사건(ui.event_radar.v1 항목) 또는 일정(ui.calendar.v1 행)을 id 로 찾아 그린다.
   * 사건: 유형·시각(처음 본 시각 따로)·출처 · 분류 칩(해석 아님) · 4단 해석(원문 기반 칸만, 빈 칸은 생산자 사유 원문) ·
   *   영향 종목 칩(→ 모달을 닫고 P-01) · 반응 · 원문 발췌(접힘) · AI 메모(제목 기반 — 4단 밖) · [원문 열기 ↗](https 만).
   * 일정: 머리줄 한 줄 = 종류 · 국가 · 발표 시각 · 중요도(선언 규칙 id 는 툴팁) · 이전 값, 본문 첫 줄 = 무엇을 재는 지표인지(사전
   *   macroIndicator 에 있을 때만) · 예상(설문)·모델 예측·발표 중 값이 있는 칸만(셋 다 없으면 "예상·발표 전" 한 줄, 사유는 툴팁) ·
   *   결정론 해석 · 발표 뒤 반응(관측이 있을 때만) · 출처(사전 이름, 원 코드는 툴팁 — 발 줄의 작은 글). 2026-09-28 대표님 폰 피드백.
   *   2026-09-27 대표님 "원 코드·JSON 말고": 해석 코드(MATCHED_CONSENSUS · CONFIRMED_RISK_OFF · T30M_OBSERVED · 규칙 판)와 출처 코드는
   *   사전 말(원 코드는 툴팁), 발표 뒤 반응은 축 × 창(+5분·+30분) 작은 표 + 대리 지표 설명 각주, 실적 원문은 이름표·값 줄.
   * 값이 없거나 최신 응답에서 사라졌으면 그렇다고 적는다(지어내지 않음).
   * 2026-10-26 정민님 폰 점검(일정 "2026년 9월 산업활동동향" 팝업에 "AI 해석 — 매매 판단 아님 / 국장 지표 발표값 원천 미연결 — 국가데이터처 KOSIS
   * 공개 API 로 받을 수 있음(키·통계표 확인 필요)"): 생산자 사유 · 개발 메모(발표 해석 `blank_reason` · 경제 읽기 보류 사유 · "마지막 달력 빌드에 …"
   * · 모델 이름 · 행 id)는 화면 글자가 아니다. 해석 구획은 실제 내용(요약 문장 · 방향 줄 · 관측값)이 있을 때만 선다 — 없으면 구획째 없다.
   */
  import { untrack } from 'svelte';
  import { demandTopics, desk, requestDetail, retryTopic } from '../../data/client.svelte';
  import type { CalendarRow, EventRow } from '../../data/briefing';
  import { currentError, type FetchError, type TopicState } from '../../data/protocol';
  import type { JsonObject } from '../../data/guard';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { EVENT_TYPE_LABEL } from '../../pages/brief/EventLine.svelte';
  import { CAL_INTERP, calendarTitleWithRegion, earningsEntries, interpValue, kstHm, reactionCell, reactionTable, releaseReactionTable, withUnit } from '../../pages/brief/calendar';
  import { STEP_LABELS, directionLines } from '../../pages/brief/event';
  import EventDetail from '../../pages/brief/EventDetail.svelte';
  import EconomicReading from '../../pages/brief/EconomicReading.svelte';
  import ValueView from '../../pages/brief/ValueView.svelte';
  import { jsonText } from '../../pages/brief/view';
  import SkKeyValues from '../../widgets/skeleton/SkKeyValues.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import Modal from '../Modal.svelte';
  import { tip } from '../tooltip.svelte';
  import type { OverlayEntry } from '../overlay.svelte';

  let { entry, source, id }: { entry: OverlayEntry; source: 'events' | 'calendar'; id: string } = $props();
  const TONE_WORD = { GOOD: '호재', BAD: '악재', NEUTRAL: '중립' } as const;

  // 브리핑 밖에서 열려도 값이 오도록 열려 있는 동안 요구한다.
  $effect(() => demandTopics(`p06-${entry.id}`, [source === 'events' ? 'eventRadar' : 'calendar']));

  const topic = $derived<TopicState<unknown>>(source === 'events' ? desk.eventRadar : desk.calendar);
  const error = $derived(currentError(topic));
  const ev = $derived<EventRow | null>(source === 'events' ? (desk.eventRadar.env?.data.items.find((e) => e.id === id) ?? null) : null);
  const cal = $derived<CalendarRow | null>(source === 'calendar' ? (desk.calendar.env?.data.rows.find((r) => r.id === id) ?? null) : null);
  const title = $derived(ev ? (ev.title ?? ev.id) : cal ? calendarTitleWithRegion(cal) : '이벤트');

  /**
   * 발표 해석 — 게시 목록은 행에서 빼고 `has_release_reading` 만 싣는다(FIX-1021 B8): 모달이 열린 행만 `GET /api/v1/calendar/reading?id=`
   * 한 번. 생산자 골든(압축 전)처럼 행에 그대로 있으면 그것을 쓴다. 404 = 마지막 달력 빌드에 이 행의 해석 없음(서버 문장 그대로).
   */
  type Reading = { id: string; kind: 'loading' } | { id: string; kind: 'ready'; value: JsonObject | null; blank: string | null } | { id: string; kind: 'error'; error: FetchError };
  let fetched = $state<Reading | null>(null);
  function loadReading(id: string): void {
    fetched = { id, kind: 'loading' };
    void requestDetail({ kind: 'calendarReading', id }).then((o) => {
      if (fetched?.id !== id) return;
      if (o.kind === 'error') fetched = { id, kind: 'error', error: o.error };
      else if ('release_reading' in o.env.data) fetched = { id, kind: 'ready', value: o.env.data.release_reading, blank: o.env.data.release_reading_blank_reason };
    });
  }
  $effect(() => {
    const c = cal;
    if (!c || c.release_reading || c.has_release_reading !== true) return;
    const id = c.id;
    untrack(() => {
      if (fetched?.id !== id) loadReading(id);
    });
  });
  const reading = $derived<JsonObject | null>(cal?.release_reading ?? (fetched !== null && fetched.id === cal?.id && fetched.kind === 'ready' ? fetched.value : null));
  const readingState = $derived(cal && !cal.release_reading && cal.has_release_reading === true && fetched?.id === cal.id ? fetched : null);


  /** 출처·예측 원천 코드 → 사전 말(모르면 원문), 원 코드는 툴팁. */
  const srcText = (v: unknown) => (typeof v === 'string' ? say('quality', v, v) : jsonText(v));
  const rxTable = $derived(cal ? releaseReactionTable(reading) ?? reactionTable(cal.reaction) : null);
  const rxCapturedAt = $derived(rxTable && Object.hasOwn(rxTable, 'capturedAt')
    ? rxTable.capturedAt ?? null : cal?.reaction?.captured_at ?? null);

  /**
   * 일정 값 행 — 값이 있는 칸만(2026-09-28 대표님 "— 만 줄지어 있는 행 숨김"). 셋 다 없으면 빈 목록 → 한 줄 요약.
   * 예측 원천 코드는 사전 말(원 코드는 툴팁).
   */
  interface CalValue {
    label: string;
    value: string;
    extra: string | null;
    extraTip: string | null;
  }
  const calValues = $derived.by((): CalValue[] => {
    if (!cal) return [];
    const out: CalValue[] = [];
    const e = cal.expected;
    const survey = e ? withUnit(e.survey_consensus, cal.unit) : null;
    if (survey !== null)
      out.push({ label: '예상(설문)', value: survey, extra: e?.consensus_source ? srcText(e.consensus_source) : null, extraTip: e?.consensus_source ? `원 코드 ${jsonText(e.consensus_source)}` : null });
    const model = e ? withUnit(e.model_nowcast, cal.unit) : null;
    if (model !== null)
      out.push({ label: '모델 예측', value: model, extra: e?.model_nowcast_source ? srcText(e.model_nowcast_source) : null, extraTip: e?.model_nowcast_source ? `원 코드 ${jsonText(e.model_nowcast_source)}` : null });
    const actual = withUnit(cal.actual, cal.unit);
    if (actual !== null) out.push({ label: '발표', value: actual, extra: cal.released_at ? kstStamp(cal.released_at, now.ms) : null, extraTip: null });
    return out;
  });

  /** 값이 하나도 없을 때의 한 줄 — 발표 시각이 아직이면 "예상·발표 전", 지났는데 발표값이 없으면 그렇게. 사유 원문은 툴팁. */
  const calPending = $derived.by((): { text: string; tip: string | null } | null => {
    if (!cal || calValues.length) return null;
    const due = cal.at ? Date.parse(cal.at) : null;
    const text = due !== null && due > now.ms ? '발표 전' : '발표값 아직 없음';
    const tipParts = [cal.blank_reason, typeof cal.expectation_source?.note === 'string' ? cal.expectation_source.note : null].filter((x): x is string => !!x);
    return { text, tip: tipParts.length ? tipParts.join(' · ') : null };
  });

  /** 이전 값 한 줄(최초·수정이 있으면 괄호로). 없으면 null. */
  const calPrevious = $derived.by((): string | null => {
    if (!cal?.previous) return null;
    const p = cal.previous;
    const v = withUnit(p.value, cal.unit);
    const init = withUnit(p.initial, cal.unit);
    const rev = withUnit(p.revised, cal.unit);
    if (v === null && init === null && rev === null) return null;
    const more = [init !== null ? `최초 ${init}` : null, rev !== null ? `수정 ${rev}` : null].filter(Boolean).join(' · ');
    return `이전 ${v ?? '—'}${more ? ` (${more})` : ''}`;
  });

  /** 중요도 선언 규칙(규칙 판본 · 규칙) — 화면 글자가 아니라 툴팁(내부 id). */
  const importanceTip = $derived.by((): string | null => {
    const r = cal?.importance_rule;
    if (!r) return null;
    const parts = [r.rule_version, r.rule].filter((x) => typeof x === 'string');
    return parts.length ? `선언 규칙 ${parts.join(' · ')}` : null;
  });

  /** 출처 — 사전에 있는 이름만 글자로, 원 코드·품질·상태는 툴팁. */
  const calSource = $derived.by((): { text: string; tip: string } | null => {
    const s = cal?.source;
    if (!s) return null;
    const codes = [s.attribution, s.quality].filter((x): x is string => typeof x === 'string' && x !== '');
    const names = codes.map((c) => term('quality', c)).filter((t) => t?.known).map((t) => t!.text);
    const status = typeof s.status === 'string' ? say('status', s.status, s.status) : null;
    const tipParts = [codes.length ? `원 코드 ${codes.join(' · ')}` : null, status ? `상태 ${status}` : null].filter(Boolean);
    if (!names.length && !tipParts.length) return null;
    return { text: names.length ? `출처 ${names.join(' · ')}` : '출처', tip: tipParts.join(' · ') };
  });
</script>

<Modal {entry} {title}>
  {#snippet subtitle()}
    <span class="meta">
      {#if ev}
        {#if ev.tone}<span class="tone {ev.tone}" title={ev.tone_terms?.join(' · ') || undefined}>{TONE_WORD[ev.tone]}</span>{/if}
        <span class="chip">{EVENT_TYPE_LABEL[ev.type]}</span>
        {#if ev.market}<span>{say('calendarRegion', ev.market, ev.market)}</span>{/if}
        <span class="tnum">{ev.at ? kstStamp(ev.at, now.ms) : (ev.date ?? '시각 없음')}</span>
        {#if ev.seen_at}<span class="dim">처음 본 시각 {kstStamp(ev.seen_at, now.ms)}</span>{/if}
        {#if ev.filed_date}<span class="dim tnum">제출일 {ev.filed_date}</span>{/if}
        {#if ev.source?.name}<span>{ev.source.name}</span>{/if}
        {#if ev.importance}<span class="chip">{say('importance', ev.importance, ev.importance)}</span>{/if}
      {:else if cal}
        <!-- 국가 · 발표 시각 · 중요도 · 이전 값 = 한 줄(2026-09-28 대표님) — 선언 규칙 id 는 중요도 툴팁. -->
        <span class="chip">{say('calendarKind', cal.kind, cal.kind)}</span>
        <span use:tip={term('calendarRegion', cal.market)?.known ? `원 코드 ${cal.market}` : null}>{say('calendarRegion', cal.market, cal.market)}</span>
        <span class="tnum">{cal.date}{cal.at ? ` ${kstHm(cal.at)} KST` : ''}</span>
        {#if cal.importance}<span use:tip={importanceTip}>중요도 {say('importance', cal.importance, cal.importance)}</span>{/if}
        {#if calPrevious}<span class="tnum">{calPrevious}</span>{/if}

      {:else}
        <span class="dim">불러오는 중</span>
      {/if}
    </span>
  {/snippet}

  <div class="ev">
    {#if ev}
      <EventDetail {ev} uid={entry.id} />
    {:else if cal}
      {@const what = term('macroIndicator', cal.code)}
      {#if what?.known}<p class="what">{what.text}</p>{/if}
      {#if calValues.length}
        <!-- 값이 있는 칸만. 생산자 사유 원문(blank_reason)은 표 툴팁 — 화면 글자로 반복하지 않는다. -->
        <dl class="kv" use:tip={cal.blank_reason}>
          {#each calValues as v (v.label)}
            <div>
              <dt>{v.label}</dt>
              <dd class="tnum">{v.value}{#if v.extra}<span class="src" use:tip={v.extraTip}> · {v.extra}</span>{/if}</dd>
            </div>
          {/each}
        </dl>
      {:else if calPending}
        <p class="pending" use:tip={calPending.tip}>{calPending.text}</p>
      {/if}
      {#if cal.interpretation}
        {@const interp = cal.interpretation}
        <section aria-labelledby="ev-{entry.id}-cal">
          <h3 id="ev-{entry.id}-cal">해석</h3>
          <dl class="kv">
            {#each CAL_INTERP.filter(([k]) => Object.hasOwn(interp, k)) as [k, label, domain] (k)}
              <div><dt>{label}</dt><dd use:tip={typeof interp[k] === 'string' ? `원 코드 ${interp[k]}` : null}>{interpValue(interp[k], domain)}</dd></div>
            {/each}
          </dl>
        </section>
      {/if}
      <!-- 발표 해석이 없으면(404 · 빈 값) 아무것도 그리지 않는다 — 받는 중 골격과 연결 오류(다시 시도)만. -->
      {#if readingState?.kind === 'loading'}
        <SkLines lines={2} />
      {:else if readingState?.kind === 'error' && readingState.error.kind !== 'not_found'}
        <ErrorState error={readingState.error} retryAt={null} pending={false} onretry={() => cal && loadReading(cal.id)} />
      {/if}
      <!-- 경제 읽기 = 관측값이 있을 때만(보류 사유 문장은 화면에 올리지 않는다). -->
      <EconomicReading value={reading?.economic_reading} observedOnly />
      <!-- 발표 뒤 반응 — 관측이 없으면 구획째 숨긴다(2026-09-28 대표님). -->
      {#if cal.reaction || rxTable}
      <section aria-labelledby="ev-{entry.id}-rx">
        <h3 id="ev-{entry.id}-rx">발표 뒤 반응</h3>
        {#if rxTable}
          {#if rxTable.statusLabel}<p class="dim">{rxTable.statusLabel}</p>{/if}
          {#if rxTable.verificationLimit}<p class="dim">{rxTable.verificationLimit}</p>{/if}
          <!-- 축 × 창 표(발표 직전 대비 변화율 %) — 대리 지표 설명은 각주(생산자 근거 문장 원문). -->
          <table class="rxt">
            <caption class="visually-hidden">발표 뒤 반응 — 축별 변화율(%)</caption>
            <thead>
              <tr>
                <th scope="col">축</th>
                {#each rxTable.windows as w (w)}<th scope="col" class="end">+{w}분</th>{/each}
              </tr>
            </thead>
            <tbody>
              {#each rxTable.rows as r (r.axis)}
                {@const ni = rxTable.notes.findIndex((n) => n.axis === r.axis)}
                <tr>
                  <th scope="row" use:tip={`원 코드 ${r.axis}`}>{r.label}{#if ni >= 0}<sup>{ni + 1}</sup>{/if}</th>
                  {#each r.cells as c, j (j)}
                    <td class="end tnum" class:up={c !== null && c > 0} class:down={c !== null && c < 0}>{reactionCell(c)}</td>
                  {/each}
                </tr>
                {#if r.gap}<tr class="gap-row"><td colspan={rxTable.windows.length + 1}>{r.label} 관측 제한 — {r.gap}</td></tr>{/if}
              {/each}
            </tbody>
          </table>
          {#if rxTable.notes.length}
            <ol class="notes">
              {#each rxTable.notes as n (n.axis)}<li>{n.label} — {n.text}</li>{/each}
            </ol>
          {/if}
          {#if rxCapturedAt}<p class="dim">관측 {kstStamp(rxCapturedAt, now.ms)}</p>{/if}
        {:else}
          <!-- 모양이 표로 옮길 수 없는 반응 원문 — 구조 렌더러(JSON 문자열로 찍지 않는다). -->
          <div class="rest"><ValueView value={cal.reaction} /></div>
        {/if}
      </section>
      {/if}
      {#if reading}
        {@const rr = reading}
        {@const ex = rr.explanation && typeof rr.explanation === 'object' && !Array.isArray(rr.explanation) ? (rr.explanation as Record<string, unknown>) : null}
        {@const sm = rr.summary && typeof rr.summary === 'object' && !Array.isArray(rr.summary) ? (rr.summary as Record<string, unknown>) : null}
        {@const smText = sm && typeof sm.text === 'string' && sm.text !== '' ? sm.text : null}
        {@const exLines = ex ? directionLines(ex).filter((line) => line !== ex.label) : []}
        <!-- AI 해석 = 요약 문장이나 방향 줄이 있을 때만(생산자 blank_reason · 모델 이름은 화면에 올리지 않는다 — 모델은 시각 툴팁). -->
        {#if smText || exLines.length}
          <section aria-labelledby="ev-{entry.id}-ai-release">
            <h3 id="ev-{entry.id}-ai-release">{ex && typeof ex.label === 'string' ? ex.label : 'AI 해석 — 매매 판단 아님'}</h3>
            {#if smText}
              <p class="ai">{smText}</p>
              <p class="dim" use:tip={typeof sm?.model === 'string' ? sm.model : null}>발표 사실만 근거{typeof sm?.generated_at === 'string' ? ` · ${kstStamp(sm.generated_at, now.ms)}` : ''}</p>
            {/if}
            <!-- 방향 = 보정 분류(AI 분류 — 확신도·기준 동봉, 기준 미달이면 판단 보류) · 위험 = 생성 해설. 라벨은 머리말에 이미 있다. -->
            {#each exLines as line, i (i)}<p class="ai">{line}</p>{/each}
          </section>
        {/if}
      {/if}
      {#if cal.earnings}
        <section aria-labelledby="ev-{entry.id}-earn">
          <h3 id="ev-{entry.id}-earn">실적 일정</h3>
          <dl class="kv">
            {#each earningsEntries(cal.earnings) as e (e.key)}
              <div><dt use:tip={`원 키 ${e.key}`}>{e.label}</dt><dd>{e.value}{#if e.why}<span class="why">{e.why}</span>{/if}</dd></div>
            {/each}
          </dl>
        </section>
      {/if}
    {:else if topic.env !== null}
      <p class="dim">이 {source === 'events' ? '사건' : '일정'}은 지금 목록에 없습니다.</p>
    {:else if error}
      <ErrorState
        {error}
        retryAt={topic.kind === 'error' ? topic.retryAt : null}
        pending={topic.kind === 'loading'}
        onretry={() => retryTopic(source === 'events' ? 'eventRadar' : 'calendar')}
      />
    {:else}
      <p class="headline" aria-hidden="true"><Skeleton width="86%" height="18px" /></p>
      <SkKeyValues labels={STEP_LABELS} />
      <SkLines lines={4} />
    {/if}
  </div>

  {#snippet footer()}
    <div class="actions">
      {#if ev?.source?.url}
        <a class="act" href={ev.source.url} target="_blank" rel="noopener noreferrer">원문 열기 ↗</a>
      {:else if cal?.source?.url}
        <a class="act" href={cal.source.url} target="_blank" rel="noopener noreferrer">출처 열기 ↗</a>
      {/if}
      {#if calSource}<span class="off" use:tip={calSource.tip || null}>{calSource.text}</span>{/if}
    </div>
  {/snippet}
</Modal>

<style>
  .meta {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 8px;
  }


  /* 호재 · 악재 · 중립 표지(BRIEF §1.7 — 서버 판정만, 없으면 그리지 않음). */
  .tone {
    padding: 0 7px;
    border-radius: 999px;
    font-size: var(--fs-12);
    font-weight: 600;
    line-height: 1.6;
  }
  .tone.GOOD {
    color: var(--up);
    background: var(--up-soft);
  }
  .tone.BAD {
    color: var(--down);
    background: var(--down-soft);
  }
  .tone.NEUTRAL {
    color: var(--ink2);
    background: var(--s3);
  }

  .chip {
    font-size: var(--fs-12);
    color: var(--ink2);
    background: var(--s2);
    border-radius: var(--r-chip);
    padding: 0 6px;
  }

  .dim {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  /* SB-52: 빈 칸 옆의 사유 문장. */
  .why {
    margin-left: 6px;
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .ev {
    display: grid;
    gap: 18px;
  }

  .headline {
    display: flex;
    align-items: center;
    height: 26px;
  }

  h3 {
    margin-bottom: 6px;
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink3);
  }












  .rest {
    margin-top: 6px;
    min-width: 0;
  }

  .src {
    color: var(--ink3);
  }

  .rxt {
    width: 100%;
    max-width: 420px;
    border-collapse: collapse;
    font-size: var(--fs-13);
  }

  .rxt th,
  .rxt td {
    padding: 6px 8px;
    text-align: left;
    border-bottom: 1px solid var(--line);
  }

  .rxt thead th {
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
  }

  .rxt tbody th {
    font-weight: 400;
    color: var(--ink2);
  }

  .rxt .end {
    text-align: right;
  }

  .rxt .up {
    color: var(--up);
  }

  .rxt .down {
    color: var(--down);
  }

  .gap-row td {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  sup {
    margin-left: 2px;
    font-size: 10px;
    color: var(--ink3);
  }

  .notes {
    margin: 6px 0 0;
    padding-left: 18px;
    list-style: decimal;
    font-size: var(--fs-12);
    line-height: 1.5;
    color: var(--ink3);
  }




  .ai {
    font-size: var(--fs-14);
    line-height: 1.6;
    color: var(--ink);
  }

  .kv {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    column-gap: 12px;
    margin: 0;
  }

  .kv div {
    display: contents;
  }

  .kv dt,
  .kv dd {
    padding: 6px 0;
    font-size: var(--fs-13);
    border-bottom: 1px solid var(--line);
  }

  .kv dt {
    color: var(--ink3);
  }

  .kv dd {
    margin: 0;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 14px;
  }

  .what {
    font-size: var(--fs-14);
    line-height: 1.55;
    color: var(--ink2);
  }

  .pending {
    font-size: var(--fs-14);
    color: var(--ink3);
  }

  .act {
    display: inline-flex;
    align-items: center;
    height: 34px;
    padding: 0 12px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-14);
    color: var(--ink);
  }

  .off {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  /* 폰(정민님 10-26 폰 문법) — 본문 · 머리 보조 글 13px 하한(안쪽 EventDetail 까지), 원문 · 출처 열기 단추 44px. */
  @media (max-width: 760px) {
    .ev,
    .meta {
      --fs-12: 13px;
    }

    .off {
      font-size: 13px;
    }

    .act {
      display: inline-flex;
      align-items: center;
      height: auto;
      min-height: 44px;
      font-size: 15px;
    }
  }
</style>
