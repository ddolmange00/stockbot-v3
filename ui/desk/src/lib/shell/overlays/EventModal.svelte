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
   */
  import { demandTopics, desk, retryTopic } from '../../data/client.svelte';
  import type { CalendarRow, EventRow } from '../../data/briefing';
  import { currentError, type TopicState } from '../../data/protocol';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { EVENT_TYPE_LABEL } from '../../pages/brief/EventLine.svelte';
  import { CAL_INTERP, calendarTitle, earningsEntries, interpValue, kstHm, reactionCell, reactionTable, releaseReactionTable, withUnit } from '../../pages/brief/calendar';
  import { STEP_LABELS, axisBasisLine, directionLines, factLines, steps } from '../../pages/brief/event';
  import FactList from '../../pages/brief/FactList.svelte';
  import EconomicReading from '../../pages/brief/EconomicReading.svelte';
  import ValueView from '../../pages/brief/ValueView.svelte';
  import { jsonText } from '../../pages/brief/view';
  import SkKeyValues from '../../widgets/skeleton/SkKeyValues.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import Modal from '../Modal.svelte';
  import { tip } from '../tooltip.svelte';
  import { overlays, type OverlayEntry } from '../overlay.svelte';

  let { entry, source, id }: { entry: OverlayEntry; source: 'events' | 'calendar'; id: string } = $props();

  // 브리핑 밖에서 열려도 값이 오도록 열려 있는 동안 요구한다.
  $effect(() => demandTopics(`p06-${entry.id}`, [source === 'events' ? 'eventRadar' : 'calendar']));

  const topic = $derived<TopicState<unknown>>(source === 'events' ? desk.eventRadar : desk.calendar);
  const error = $derived(currentError(topic));
  const ev = $derived<EventRow | null>(source === 'events' ? (desk.eventRadar.env?.data.items.find((e) => e.id === id) ?? null) : null);
  const cal = $derived<CalendarRow | null>(source === 'calendar' ? (desk.calendar.env?.data.rows.find((r) => r.id === id) ?? null) : null);
  const title = $derived(ev ? (ev.title ?? ev.id) : cal ? calendarTitle(cal) : '이벤트');

  function openSymbol(market: string | null, code: string) {
    // 드로어를 열면 모달은 닫힌다(overlay.svelte — 드로어가 그 위 층을 대체).
    if (market) overlays.open('drawer', { type: 'symbol', market, code });
  }

  /** 출처·예측 원천 코드 → 사전 말(모르면 원문), 원 코드는 툴팁. */
  const srcText = (v: unknown) => (typeof v === 'string' ? say('quality', v, v) : jsonText(v));
  const rxTable = $derived(cal ? releaseReactionTable(cal.release_reading) ?? reactionTable(cal.reaction) : null);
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
    const text = due !== null && due > now.ms ? '예상·발표 전' : '예상 없음 · 발표값 미수신';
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
        <span class="chip">{EVENT_TYPE_LABEL[ev.type]}</span>
        {#if ev.market}<span class="mono">{ev.market}</span>{/if}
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
        {#if cal.importance}<span use:tip={importanceTip}>중요도 {say('importance', cal.importance, cal.importance)}</span>{:else}<span class="dim" use:tip={'계약 공백 — 생산자 중요도 미제공'}>중요도 —</span>{/if}
        {#if calPrevious}<span class="tnum">{calPrevious}</span>{/if}

      {:else}
        <span class="dim">불러오는 중</span>
      {/if}
    </span>
  {/snippet}

  <div class="ev">
    {#if ev}
      {#if ev.classification && (ev.classification.category_label || ev.classification.form_label || ev.classification.risk_level)}
        <p class="chips">
          {#each [say('category', ev.classification.category_label, ''), ev.classification.form_label ?? '', say('risk', ev.classification.risk_level, '')] as c, i (i)}
            {#if c}<span class="chip">{c}</span>{/if}
          {/each}
          <span class="dim">분류(해석 아님)</span>
        </p>
      {/if}

      <section aria-labelledby="ev-{entry.id}-steps">
        <h3 id="ev-{entry.id}-steps">해석 — 원문 기반</h3>
        {#if ev.interpretation === null}
          <p class="dim">{ev.blank_reason ?? '해석 없음 — 사유 미제공'}</p>
        {:else}
          <ol class="steps">
            {#each steps(ev.interpretation, ev.reaction) as s, i (s.label)}
              <li>
                <span class="n mono" aria-hidden="true">{i + 1}</span>
                <span class="sk">{s.label}</span>
                {#if s.lines.length}
                  <span class="v">{#each s.lines as line, j (j)}<span class="line">{line}</span>{/each}</span>
                {:else}
                  <span class="v dim">없음</span>
                {/if}
              </li>
            {/each}
          </ol>
          {@const why = [
            ev.interpretation.blank_reason,
            ev.interpretation.status ? `해석 상태 ${say('status', ev.interpretation.status, ev.interpretation.status)}` : null,
            ev.interpretation.document_status ? `문서 ${say('document', ev.interpretation.document_status, ev.interpretation.document_status)}` : null,
          ].filter((x): x is string => !!x)}
          {#if why.length}
            <p class="dim why">{why.join(' · ')}</p>
          {/if}
          {#if ev.reaction}
            <!-- 반응 축 값 = 발표 직전 완결 5분봉 대비 변화율(%, §15). 축 근거 원문을 함께 — US2Y 는 수익률 방향 대리값(bp 아님). -->
            {@const basis = axisBasisLine(ev.reaction.axis_rows)}
            {#if basis}<p class="dim">반응 축 근거 — {basis}</p>{/if}
          {/if}
          {#if ev.interpretation.meaning}
            {@const m = ev.interpretation.meaning}
            <p class="dim">의미 출처 — {jsonText(m.basis ?? null)} · 모델 {jsonText(m.model ?? null)}{typeof m.generated_at === 'string' ? ` · ${kstStamp(m.generated_at, now.ms)}` : ''}</p>
          {/if}
          <FactList facts={factLines(ev.interpretation.facts)} total={ev.interpretation.facts_total ?? null} />
        {/if}
      </section>

      <section aria-labelledby="ev-{entry.id}-sym">
        <h3 id="ev-{entry.id}-sym">영향 종목 · 반응</h3>
        {#if ev.symbols.length}
          <p class="chips">
            {#each ev.symbols as s, i (i)}
              <button type="button" class="sym" disabled={!s.market} onclick={() => openSymbol(s.market, s.code)}>{s.name ?? s.code}</button>
            {/each}
          </p>
        {:else}
          <p class="dim">영향 종목 없음</p>
        {/if}
        <!-- 반응의 확인 코드·반응 축·관측 불가 사유는 방향·리스크 칸에 — 여기는 그 밖의 원문 칸(as_of · intraday_status · kr_next_session 등)을
             구조 렌더러로(원문 JSON 문자열로 찍지 않는다). -->
        {#if ev.reaction === null}
          <p class="rx">반응 관측 없음</p>
        {:else if Object.keys(ev.reaction.rest).length}
          <div class="rest"><ValueView value={ev.reaction.rest} /></div>
        {/if}
      </section>

      {#if ev.provider_text}
        <details class="raw">
          <summary>원문 발췌 · 발행처 요약</summary>
          <p class="raw-body">{ev.provider_text}</p>
        </details>
      {/if}

      {#if ev.ai_note?.text || ev.ai_note?.kr_impact}
        <section aria-labelledby="ev-{entry.id}-ai">
          <h3 id="ev-{entry.id}-ai">AI 메모 · 제목 기반</h3>
          {#if ev.ai_note.text}<p class="ai">{ev.ai_note.text}</p>{/if}
          {#if ev.ai_note.kr_impact}<p class="ai">국장 영향 — {ev.ai_note.kr_impact}</p>{/if}
          <p class="dim">{ev.ai_note.model ?? '모델 미상'}{ev.ai_note.generated_at ? ` · ${kstStamp(ev.ai_note.generated_at, now.ms)}` : ''}</p>
        </section>
      {/if}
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
          <h3 id="ev-{entry.id}-cal">해석 — 결정론 규칙</h3>
          <dl class="kv">
            {#each CAL_INTERP.filter(([k]) => Object.hasOwn(interp, k)) as [k, label, domain] (k)}
              <div><dt>{label}</dt><dd use:tip={typeof interp[k] === 'string' ? `원 코드 ${interp[k]}` : null}>{interpValue(interp[k], domain)}</dd></div>
            {/each}
          </dl>
        </section>
      {/if}
      <EconomicReading value={cal.release_reading?.economic_reading} blankReason={typeof cal.release_reading?.economic_reading_blank_reason === 'string' ? cal.release_reading.economic_reading_blank_reason : null} />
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
      {#if cal.release_reading}
        {@const rr = cal.release_reading}
        {@const ex = rr.explanation && typeof rr.explanation === 'object' && !Array.isArray(rr.explanation) ? (rr.explanation as Record<string, unknown>) : null}
        {@const sm = rr.summary && typeof rr.summary === 'object' && !Array.isArray(rr.summary) ? (rr.summary as Record<string, unknown>) : null}
        <section aria-labelledby="ev-{entry.id}-ai-release">
          <h3 id="ev-{entry.id}-ai-release">{ex && typeof ex.label === 'string' ? ex.label : 'AI 해석 — 매매 판단 아님'}</h3>
          {#if sm && typeof sm.text === 'string'}
            <p class="ai">{sm.text}</p>
            <p class="dim">발표 사실만 근거 · {jsonText(sm.model ?? null)}{typeof sm.generated_at === 'string' ? ` · ${kstStamp(sm.generated_at, now.ms)}` : ''}</p>
          {:else}
            <p class="dim">{typeof rr.blank_reason === 'string' ? rr.blank_reason : '발표 해석 없음'}</p>
          {/if}
          <!-- 방향 = 보정 분류(AI 분류 — 확신도·기준 동봉, 기준 미달이면 판단 보류) · 위험 = 생성 해설. 라벨은 머리말에 이미 있다. -->
          {#if ex}{#each directionLines(ex).filter((line) => line !== ex.label) as line, i (i)}<p class="ai">{line}</p>{/each}{/if}
        </section>
      {/if}
      {#if cal.earnings}
        <section aria-labelledby="ev-{entry.id}-earn">
          <h3 id="ev-{entry.id}-earn">실적 일정</h3>
          <dl class="kv">
            {#each earningsEntries(cal.earnings) as e (e.key)}
              <div><dt use:tip={`원 키 ${e.key}`}>{e.label}</dt><dd>{e.value}</dd></div>
            {/each}
          </dl>
        </section>
      {/if}
    {:else if topic.env !== null}
      <p class="dim">이 {source === 'events' ? '사건' : '일정'}이 최신 응답에 없습니다(id {id}).</p>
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
      {:else}
        <!-- 누를 것이 없으니 단추 모양이 아니라 작은 글(2026-09-28 대표님). -->
        <span class="off">원문 주소 없음</span>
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

  .chips {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }

  .steps {
    display: grid;
    border-top: 1px solid var(--line);
  }

  .steps li {
    display: grid;
    grid-template-columns: 20px 88px minmax(0, 1fr);
    align-items: start;
    gap: 8px;
    padding: 9px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  .n {
    font-size: var(--fs-12);
    color: var(--accent);
    line-height: 1.6;
  }

  .sk {
    font-size: var(--fs-13);
    color: var(--ink2);
    line-height: 1.6;
  }

  .v {
    color: var(--ink);
    line-height: 1.6;
    overflow-wrap: anywhere;
  }

  .v .line {
    display: block;
  }

  .why {
    margin-top: 6px;
  }

  .sym {
    height: 24px;
    padding: 0 8px;
    font-size: var(--fs-13);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    color: var(--ink);
  }

  .sym:hover:not(:disabled) {
    background: var(--s2);
  }

  .rx {
    margin-top: 6px;
    font: 400 var(--fs-12) / 1.5 var(--f-mono);
    color: var(--ink2);
    overflow-wrap: anywhere;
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

  .raw {
    border: 1px solid var(--line);
    border-radius: var(--r-panel);
  }

  .raw summary {
    padding: 8px 12px;
    font-size: var(--fs-13);
    color: var(--ink2);
    cursor: pointer;
  }

  .raw-body {
    padding: 0 12px 12px;
    font-size: var(--fs-14);
    line-height: 1.6;
    color: var(--ink);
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
</style>
