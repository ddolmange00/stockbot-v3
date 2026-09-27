<script lang="ts">
  import { say } from '../../glossary';
  /**
   * P-06 이벤트 모달(§6 · §15) — 사건(ui.event_radar.v1 항목) 또는 일정(ui.calendar.v1 행)을 id 로 찾아 그린다.
   * 사건: 유형·시각(처음 본 시각 따로)·출처 · 분류 칩(해석 아님) · 4단 해석(원문 기반 칸만, 빈 칸은 생산자 사유 원문) ·
   *   영향 종목 칩(→ 모달을 닫고 P-01) · 반응 · 원문 발췌(접힘) · AI 메모(제목 기반 — 4단 밖) · [원문 열기 ↗](https 만).
   * 일정: 예상(설문)·모델 예측·발표·이전(수정) · 결정론 해석 · 발표 뒤 반응 · 출처(원 코드는 제목 툴팁).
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
  import { CAL_INTERP, calendarTitle, earningsEntries, interpValue, kstHm, reactionCell, reactionTable, withUnit } from '../../pages/brief/calendar';
  import { STEP_LABELS, axisBasisLine, factLines, steps } from '../../pages/brief/event';
  import FactList from '../../pages/brief/FactList.svelte';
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

  /** 일정 값 + 행 단위(원문 그대로, 환산 없음) — 값이 없으면 "—". */
  const withRowUnit = (row: CalendarRow, value: unknown) => withUnit(value, row.unit) ?? '—';

  /** 출처·예측 원천 코드 → 사전 말(모르면 원문), 원 코드는 툴팁. */
  const srcText = (v: unknown) => (typeof v === 'string' ? say('quality', v, v) : jsonText(v));
  const rxTable = $derived(cal ? reactionTable(cal.reaction) : null);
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
        <span class="chip">{say('calendarKind', cal.kind, cal.kind)}</span>
        <span class="mono">{cal.market}</span>
        <span class="tnum">{cal.date}{cal.at ? ` ${kstHm(cal.at)} KST` : ''}</span>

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
      <dl class="kv">
        <div>
          <dt>예상(설문)</dt>
          <dd class="tnum">{cal.expected ? withRowUnit(cal, cal.expected.survey_consensus) : '—'}{#if cal.expected?.consensus_source}<span class="src" use:tip={`원 코드 ${jsonText(cal.expected.consensus_source)}`}> · {srcText(cal.expected.consensus_source)}</span>{/if}</dd>
        </div>
        <div>
          <dt>모델 예측</dt>
          <dd class="tnum">{cal.expected ? withRowUnit(cal, cal.expected.model_nowcast) : '—'}{#if cal.expected?.model_nowcast_source}<span class="src" use:tip={`원 코드 ${jsonText(cal.expected.model_nowcast_source)}`}> · {srcText(cal.expected.model_nowcast_source)}</span>{/if}</dd>
        </div>
        <div>
          <dt>발표</dt>
          <dd class="tnum">{withRowUnit(cal, cal.actual)}{cal.released_at ? ` · ${kstStamp(cal.released_at, now.ms)}` : ''}</dd>
        </div>
        <div>
          <dt>이전(수정)</dt>
          <dd class="tnum">
            {cal.previous
              ? `${withRowUnit(cal, cal.previous.value)} · 최초 ${withRowUnit(cal, cal.previous.initial)} · 수정 ${withRowUnit(cal, cal.previous.revised)}`
              : '—'}
          </dd>
        </div>
        <div>
          <dt>중요도</dt>
          {#if cal.importance}
            <dd>{say('importance', cal.importance, cal.importance)}{#if cal.importance_rule}<span class="dim"> · 선언 규칙 {jsonText(cal.importance_rule.rule_version ?? null)}</span>{/if}</dd>
          {:else}
            <dd class="dim">계약 공백 — 생산자 중요도 미제공</dd>
          {/if}
        </div>
      </dl>
      {#if cal.blank_reason}<p class="dim">{cal.blank_reason}</p>{/if}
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
      <section aria-labelledby="ev-{entry.id}-rx">
        <h3 id="ev-{entry.id}-rx">발표 뒤 반응</h3>
        {#if cal.reaction && rxTable}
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
                {#if r.gap}<tr class="gap-row"><td colspan={rxTable.windows.length + 1}>{r.label} 값 없음 — {r.gap}</td></tr>{/if}
              {/each}
            </tbody>
          </table>
          {#if rxTable.notes.length}
            <ol class="notes">
              {#each rxTable.notes as n (n.axis)}<li>{n.label} — {n.text}</li>{/each}
            </ol>
          {/if}
          {#if cal.reaction.captured_at}<p class="dim">관측 {kstStamp(cal.reaction.captured_at, now.ms)}</p>{/if}
        {:else if cal.reaction}
          <!-- 모양이 표로 옮길 수 없는 반응 원문 — 구조 렌더러(JSON 문자열로 찍지 않는다). -->
          <div class="rest"><ValueView value={cal.reaction} /></div>
        {:else}
          <p class="dim">반응 관측 없음</p>
        {/if}
      </section>
      {#if cal.release_reading}
        {@const rr = cal.release_reading}
        {@const ex = rr.explanation && typeof rr.explanation === 'object' && !Array.isArray(rr.explanation) ? (rr.explanation as Record<string, unknown>) : null}
        {@const sm = rr.summary && typeof rr.summary === 'object' && !Array.isArray(rr.summary) ? (rr.summary as Record<string, unknown>) : null}
        <section aria-labelledby="ev-{entry.id}-ai-release">
          <h3 id="ev-{entry.id}-ai-release">{ex && typeof ex.label === 'string' ? ex.label : 'AI 해석 — 매매 판단 아님'}</h3>
          {#if sm && typeof sm.text === 'string'}
            <p class="ai">{sm.text}</p>
            {#if ex}
              <p class="ai">방향 {jsonText(ex.stance ?? null)} — {jsonText(ex.stance_evidence ?? null)}</p>
              {#if Array.isArray(ex.risks)}{#each ex.risks as r, i (i)}<p class="ai">위험 {jsonText(r)}</p>{/each}{/if}
            {/if}
            <p class="dim">발표 사실만 근거 · {jsonText(sm.model ?? null)}{typeof sm.generated_at === 'string' ? ` · ${kstStamp(sm.generated_at, now.ms)}` : ''}</p>
          {:else}
            <p class="dim">{typeof rr.blank_reason === 'string' ? rr.blank_reason : '발표 해석 없음'}</p>
          {/if}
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
      {#if cal.source && (cal.source.attribution || cal.source.quality || cal.source.status)}
        <p class="dim">
          출처 — {[cal.source.attribution, cal.source.quality].filter((x) => x !== null && x !== undefined).map(srcText).join(' · ')}{cal.source.status
            ? ` · ${typeof cal.source.status === 'string' ? say('status', cal.source.status, cal.source.status) : jsonText(cal.source.status)}`
            : ''}
        </p>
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
        <span class="act off">원문 주소 없음</span>
      {/if}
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
    gap: 8px;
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

  .act.off {
    border-style: dashed;
    color: var(--ink3);
  }
</style>
