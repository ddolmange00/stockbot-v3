<script lang="ts">
  /**
   * 일정 하나의 상세(DESK-1101 §5-3 · 정민님 11-01 시안 B "목록 옆 상세") — 캘린더 탭 오른쪽 칸(PC) · 아래 시트(폰) · 오늘 화면에서 연
   * 일정 모달(P-06, `EventModal`)이 같은 부품을 쓴다(그림 한 곳). 위에서부터: 이름(나라 포함) · 종류 · 시각 · 중요도 → 무엇을 재는 지표인지
   * (사전에 있을 때) → 실제 · 이전 · 예상 · 이전 대비(서버 `versus` — 이전 대비는 서버가 뺀 값, 기준 이름과 함께) · 모델 예측(있을 때) →
   * 해석 문장(발표 해석의 AI 요약 · 방향 줄 — 없으면 상태 한 줄, 사유는 표지 툴팁) → 지난 발표 막대(같은 지표의 실제치 있는 발표, 이번 발표
   * 강조 — 서버 `history`) → 결정론 해석 → 경제적 의미 · 고용 구성(EconomicReading · LaborContext) → 발표 뒤 반응 표 → 실적 일정 → 출처.
   * 값 · 사유는 서버 그대로(옛 EventModal 일정 갈래의 구획 전부를 옮김 — §5-10). 생산자 개발 메모 · 모델 이름은 화면 글자가 아니다(툴팁).
   */
  import { untrack } from 'svelte';
  import { requestDetail } from '../../data/client.svelte';
  import type { CalendarReadingData, CalendarRow } from '../../data/briefing';
  import type { FetchError } from '../../data/protocol';
  import { kstStamp } from '../../format';
  import { say, term } from '../../glossary';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Mark from '../../widgets/state/Mark.svelte';
  import { CAL_INTERP, calendarTitleWithRegion, earningsEntries, interpValue, kstHm, reactionCell, reactionTable, releaseReactionTable, withUnit } from './calendar';
  import { detailFacts, historyBars } from './calendarDetail';
  import { directionLines } from './event';
  import EconomicReading from './EconomicReading.svelte';
  import ValueView from './ValueView.svelte';
  import { dayLabel, jsonText } from './view';

  let {
    row,
    uid,
    heading = true,
  }: {
    row: CalendarRow;
    /** 머리 id 접두(같은 화면에 둘 이상 있을 때 겹치지 않게). */
    uid: string | number;
    /** 이름 줄을 그릴지 — 모달은 제 제목이 있어 false. */
    heading?: boolean;
  } = $props();

  /**
   * 읽기 경로(`GET /api/v1/calendar/reading?id=` — 발표 해석 · 이전 대비 · 지표 이력)는 고른 행만 한 번. 지표 행은 늘, 실적 행은 해석이
   * 있다고 한 행만. 생산자 골든(압축 전)처럼 행에 해석이 그대로 있으면 그것도 쓴다. 404 = 마지막 달력 빌드에 이 행의 항목 없음.
   */
  type Load = { id: string; kind: 'loading' } | { id: string; kind: 'ready'; data: CalendarReadingData } | { id: string; kind: 'error'; error: FetchError };
  let fetched = $state<Load | null>(null);
  const wants = (r: CalendarRow) => r.kind === 'MACRO' || r.has_release_reading === true;
  function load(id: string): void {
    fetched = { id, kind: 'loading' };
    void requestDetail({ kind: 'calendarReading', id }).then((o) => {
      if (fetched?.id !== id) return;
      if (o.kind === 'error') fetched = { id, kind: 'error', error: o.error };
      else if ('release_reading' in o.env.data) fetched = { id, kind: 'ready', data: o.env.data };
    });
  }
  $effect(() => {
    const r = row;
    if (!wants(r)) return;
    untrack(() => {
      if (fetched?.id !== r.id) load(r.id);
    });
  });
  const got = $derived(fetched !== null && fetched.id === row.id ? fetched : null);
  const data = $derived(got?.kind === 'ready' ? got.data : null);
  const reading = $derived(row.release_reading ?? data?.release_reading ?? null);

  // 예상은 값이 있을 때만(2026-11-02 P0-8 — 원천이 채우지 않는 칸을 "원천 없음"으로 세우지 않는다). 실제 · 이전 · 이전 대비는 그대로.
  const facts = $derived(row.kind === 'MACRO' ? detailFacts(row, data, now.minute).filter((f) => f.key !== 'expected' || f.value !== null) : []);
  const bars = $derived(row.kind === 'MACRO' ? historyBars(data?.history ?? null, row.id) : null);
  const unit = $derived(row.unit ?? data?.history?.unit ?? null);
  const what = $derived(term('macroIndicator', row.code));

  /** 모델 예측 한 줄(값이 있을 때만 — 원천 코드는 사전 말, 원 코드는 툴팁). */
  const srcText = (v: unknown) => (typeof v === 'string' ? say('quality', v, v) : jsonText(v));
  const model = $derived.by(() => {
    const e = row.expected;
    const value = e ? withUnit(e.model_nowcast, row.unit) : null;
    if (value === null) return null;
    return { value, source: e?.model_nowcast_source ? srcText(e.model_nowcast_source) : null, code: e?.model_nowcast_source ? `원 코드 ${jsonText(e.model_nowcast_source)}` : null };
  });

  /** 해석 문장 — 발표 해석의 AI 요약 · 방향 줄(서버 문장). 없으면 상태 한 줄(사유 원문은 표지 툴팁). */
  const isObj = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v);
  const ai = $derived.by(() => {
    if (!reading) return null;
    const ex = isObj(reading.explanation) ? reading.explanation : null;
    const sm = isObj(reading.summary) ? reading.summary : null;
    const text = sm && typeof sm.text === 'string' && sm.text !== '' ? sm.text : null;
    const lines = ex ? directionLines(ex).filter((line) => line !== ex.label) : [];
    if (!text && !lines.length) return null;
    return {
      label: ex && typeof ex.label === 'string' ? ex.label : 'AI 해석 — 매매 판단 아님',
      text,
      lines,
      at: sm && typeof sm.generated_at === 'string' ? sm.generated_at : null,
      model: sm && typeof sm.model === 'string' ? sm.model : null,
    };
  });
  /** 해석이 없을 때의 한 줄 — 발표 전 · 해석 대상 밖 · 원천 없음 등(서버 상태의 문장), 사유 원문은 툴팁. */
  const noRead = $derived.by((): { text: string; why: string | null } | null => {
    if (ai || row.kind !== 'MACRO') return null;
    const status = reading && typeof reading.status === 'string' ? reading.status : null;
    const reason = reading && typeof reading.reason === 'string' ? reading.reason : null;
    if (status === 'BEFORE_RELEASE') return { text: '발표 전 — 해석은 발표 뒤', why: reason };
    if (status === 'OUT_OF_WINDOW') return { text: reason ?? '해석 기간이 지난 발표', why: null };
    if (status === 'NO_SOURCE') return { text: '발표값 원천이 없어 해석하지 않음', why: reason };
    return { text: '이 발표의 해석 없음', why: data?.release_reading_blank_reason ?? (reading && typeof reading.blank_reason === 'string' ? reading.blank_reason : null) };
  });

  const rxTable = $derived(releaseReactionTable(reading) ?? reactionTable(row.reaction));
  const rxCapturedAt = $derived(rxTable && Object.hasOwn(rxTable, 'capturedAt') ? (rxTable.capturedAt ?? null) : (row.reaction?.captured_at ?? null));

  /** 중요도 선언 규칙(규칙 판본 · 규칙) — 화면 글자가 아니라 툴팁(내부 id). */
  const importanceTip = $derived.by((): string | null => {
    const r = row.importance_rule;
    if (!r) return null;
    const parts = [r.rule_version, r.rule].filter((x) => typeof x === 'string');
    return parts.length ? `선언 규칙 ${parts.join(' · ')}` : null;
  });
  /** 출처 — 사전에 있는 이름만 글자로, 원 코드 · 품질 · 상태는 툴팁. */
  const source = $derived.by((): { text: string; tip: string } | null => {
    const s = row.source;
    if (!s) return null;
    const codes = [s.attribution, s.quality].filter((x): x is string => typeof x === 'string' && x !== '');
    const names = codes.map((c) => term('quality', c)).filter((t) => t?.known).map((t) => t!.text);
    const status = typeof s.status === 'string' ? say('status', s.status, s.status) : null;
    const tipParts = [codes.length ? `원 코드 ${codes.join(' · ')}` : null, status ? `상태 ${status}` : null].filter(Boolean);
    if (!names.length && !tipParts.length) return null;
    return { text: names.length ? `출처 ${names.join(' · ')}` : '출처', tip: tipParts.join(' · ') };
  });
  const barTip = (c: { date: string | null; value: number; current: boolean }) =>
    `${c.date ? dayLabel(c.date) : '날짜 없음'} · ${jsonText(c.value)}${unit ? ` ${jsonText(unit)}` : ''}${c.current ? ' · 이번 발표' : ''}`;
</script>

<article class="cd" aria-labelledby={heading ? `cd-${uid}-name` : undefined}>
  {#if heading}<h3 class="name" id="cd-{uid}-name">{calendarTitleWithRegion(row)}</h3>{/if}
  <!-- 종류 · 국가 · 발표 시각 · 중요도 한 줄(2026-09-28 대표님) — 선언 규칙 id 는 중요도 툴팁. -->
  <p class="meta">
    <span class="chip">{say('calendarKind', row.kind, row.kind)}</span>
    <span use:tip={term('calendarRegion', row.market)?.known ? `원 코드 ${row.market}` : null}>{say('calendarRegion', row.market, row.market)}</span>
    <span class="tnum">{row.date ? dayLabel(row.date) : '날짜 없음'}{row.at ? ` ${kstHm(row.at)} KST` : ''}</span>
    {#if row.importance}<span use:tip={importanceTip}>중요도 {say('importance', row.importance, row.importance)}</span>{/if}
  </p>
  {#if what?.known}<p class="what">{what.text}</p>{/if}

  {#if facts.length}
    <dl class="facts">
      {#each facts as f (f.key)}
        <div class="fact">
          <dt>{f.label}</dt>
          <dd class="v tnum" class:up={f.tone === 'up'} class:down={f.tone === 'down'}>
            {#if f.value === null}<Mark reason={f.why ?? '값 없음'} tone="muted" label={f.label} text="없음" />{:else}{f.value}{/if}
          </dd>
          {#if f.value !== null && f.sub}<dd class="s">{f.sub}</dd>{/if}
        </div>
      {/each}
    </dl>
    {#if model}<p class="model tnum">모델 예측 {model.value}{#if model.source}<span class="dim" use:tip={model.code}> · {model.source}</span>{/if}</p>{/if}
  {:else}
    <!-- 실적 행 — 발표값(있으면 시각과) 또는 한 줄(생산자 사유 원문은 툴팁). -->
    {@const act = withUnit(row.actual, row.unit)}
    {#if act !== null}
      <p class="model tnum">발표 {act}{row.released_at ? ` · ${kstStamp(row.released_at, now.ms)}` : ''}</p>
    {:else}
      <p class="noread" use:tip={row.blank_reason}>{row.at && Date.parse(row.at) > now.ms ? '발표 전' : '발표값 아직 없음'}</p>
    {/if}
  {/if}

  {#if ai}
    <section aria-labelledby="cd-{uid}-ai">
      <h4 id="cd-{uid}-ai">{ai.label}</h4>
      {#if ai.text}<p class="ai">{ai.text}</p>{/if}
      {#each ai.lines as line, i (i)}<p class="ai">{line}</p>{/each}
      {#if ai.text}<p class="dim" use:tip={ai.model}>발표 사실만 근거{ai.at ? ` · ${kstStamp(ai.at, now.ms)}` : ''}</p>{/if}
    </section>
  {:else if noRead && got?.kind !== 'loading'}
    <p class="noread">{noRead.text}{#if noRead.why}<Mark reason={noRead.why} tone="muted" label="해석" />{/if}</p>
  {/if}

  {#if got?.kind === 'loading'}
    <SkLines lines={3} />
  {:else if got?.kind === 'error' && got.error.kind !== 'not_found'}
    <ErrorState error={got.error} retryAt={null} pending={false} onretry={() => load(row.id)} />
  {/if}

  {#if row.kind === 'MACRO' && data?.history}
    <section aria-labelledby="cd-{uid}-hist">
      <h4 id="cd-{uid}-hist">
        지난 발표{#if bars}<span class="dim tnum"> · 최근 {bars.shown}회{bars.total > bars.shown ? ` / 전체 ${bars.total}회` : ''}{unit ? ` · ${jsonText(unit)}` : ''}</span>{/if}
      </h4>
      {#if bars}
        <div class="hist" style:--n={bars.cols.length} style:--rows="{bars.pos}fr 1px {bars.neg}fr" role="img" aria-label="지난 발표 {bars.shown}회 실제치 막대{bars.cols.some((c) => c.current) ? ' — 이번 발표 강조' : ''}">
          {#each bars.cols as c, i (c.id)}
            <div class="col" class:cur={c.current} style:--i={i} use:tip={barTip(c)}>
              <span class="hu">{#if c.upH !== null}<i class="bar" style:height="{Math.max(2, c.upH * 100)}%"></i>{/if}</span>
              <span class="zero" aria-hidden="true"></span>
              <span class="hd">{#if c.downH !== null}<i class="bar" style:height="{Math.max(2, c.downH * 100)}%"></i>{/if}</span>
              <span class="lb tnum">{c.label ?? ''}</span>
            </div>
          {/each}
        </div>
      {:else}
        <p class="dim">{data.history.rows_blank_reason ?? '실제치가 실린 지난 발표 없음'}</p>
      {/if}
    </section>
  {/if}

  {#if row.interpretation}
    {@const interp = row.interpretation}
    <section aria-labelledby="cd-{uid}-cal">
      <h4 id="cd-{uid}-cal">해석</h4>
      <dl class="kv">
        {#each CAL_INTERP.filter(([k]) => Object.hasOwn(interp, k)) as [k, label, domain] (k)}
          <div><dt>{label}</dt><dd use:tip={typeof interp[k] === 'string' ? `원 코드 ${interp[k]}` : null}>{interpValue(interp[k], domain)}</dd></div>
        {/each}
      </dl>
    </section>
  {/if}

  <!-- 경제 읽기 = 관측값이 있을 때만(보류 사유 문장은 화면에 올리지 않는다) — 고용 구성(LaborContext)은 그 안. -->
  <EconomicReading value={reading?.economic_reading} observedOnly />

  <!-- 발표 뒤 반응 — 관측이 없으면 구획째 숨긴다(2026-09-28 대표님). -->
  {#if row.reaction || rxTable}
    <section aria-labelledby="cd-{uid}-rx">
      <h4 id="cd-{uid}-rx">발표 뒤 반응</h4>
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
        <div class="rest"><ValueView value={row.reaction} /></div>
      {/if}
    </section>
  {/if}

  {#if row.earnings}
    <section aria-labelledby="cd-{uid}-earn">
      <h4 id="cd-{uid}-earn">실적 일정</h4>
      <dl class="kv">
        {#each earningsEntries(row.earnings, row.market) as e (e.key)}
          <div><dt use:tip={`원 키 ${e.key}`}>{e.label}</dt><dd>{e.value}{#if e.why}<span class="why">{e.why}</span>{/if}</dd></div>
        {/each}
      </dl>
    </section>
  {/if}

  {#if row.source?.url || source}
    <p class="src">
      {#if row.source?.url}<a class="act" href={row.source.url} target="_blank" rel="noopener noreferrer">출처 열기 ↗</a>{/if}
      {#if source}<span class="off" use:tip={source.tip || null}>{source.text}</span>{/if}
    </p>
  {/if}
</article>

<style>
  .cd {
    display: grid;
    gap: 16px;
    min-width: 0;
  }

  .name {
    font-size: var(--fs-18);
    font-weight: 600;
    line-height: 1.35;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 8px;
    margin-top: -8px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .chip {
    font-size: var(--fs-12);
    color: var(--ink2);
    background: var(--s2);
    border-radius: var(--r-chip);
    padding: 0 6px;
  }

  .what {
    font-size: var(--fs-14);
    line-height: 1.55;
    color: var(--ink2);
  }

  /* 실제 · 이전 · 예상 · 이전 대비 — 상자 없이 2 × 2 격자(이름 위 · 값 · 작은 줄). */
  .facts {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 16px 24px;
    margin: 0;
    padding-bottom: 16px;
    border-bottom: 1px solid var(--line);
  }

  .fact {
    display: grid;
    align-content: start;
    gap: 2px;
    min-width: 0;
  }

  .fact dt {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .fact dd {
    margin: 0;
  }

  .v {
    font-size: var(--fs-20);
    font-weight: 600;
    line-height: 1.25;
    color: var(--ink);
  }

  .s {
    font-size: var(--fs-12);
    line-height: 1.45;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  .model {
    margin-top: -8px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .dim {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .noread {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: var(--fs-14);
    color: var(--ink3);
  }

  h4 {
    margin-bottom: 6px;
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink3);
  }

  .ai {
    font-size: var(--fs-15);
    line-height: 1.65;
    color: var(--ink);
    word-break: keep-all;
    overflow-wrap: anywhere;
  }

  .ai + .ai {
    margin-top: 6px;
  }

  /* 지난 발표 막대 — 0 선 위 · 아래(같은 눈금), 이번 발표 = 강조색 하나. 상자 없이 가는 0 선만. */
  .hist {
    display: grid;
    grid-template-columns: repeat(var(--n), minmax(0, 1fr));
    gap: 2px;
    height: 168px;
    padding-bottom: 18px;
    min-width: 0;
  }

  .col {
    position: relative;
    display: grid;
    grid-template-rows: var(--rows);
    min-width: 0;
  }

  .col:hover {
    background: var(--s1);
  }

  .hu,
  .hd {
    position: relative;
    display: flex;
    justify-content: center;
    min-height: 0;
  }

  .hu {
    align-items: flex-end;
  }

  .hd {
    align-items: flex-start;
  }

  .zero {
    background: var(--line2);
  }

  .bar {
    display: block;
    width: 64%;
    min-width: 3px;
    background: var(--ink3);
    opacity: 0.55;
    border-radius: 2px;
    transform-origin: bottom;
    animation: rise var(--dur-rise) var(--ease-out) both;
    animation-delay: calc(var(--i) * 12ms);
  }

  .hd .bar {
    transform-origin: top;
  }

  .col.cur .bar {
    background: var(--pt);
    opacity: 1;
  }

  @keyframes rise {
    from {
      transform: scaleY(0.2);
      opacity: 0;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .bar {
      animation: none;
    }
  }

  .lb {
    position: absolute;
    left: 50%;
    bottom: -18px;
    transform: translateX(-50%);
    font-size: var(--fs-12);
    color: var(--ink3);
    white-space: nowrap;
  }

  .col.cur .lb {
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

  .why {
    margin-left: 6px;
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .rest {
    margin-top: 6px;
    min-width: 0;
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

  .gap-row td {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  sup {
    margin-left: 2px;
    font-size: var(--fs-12);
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

  .src {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 14px;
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

  /* 폰 — 보조 글자 13px 하한, 출처 단추 44px. */
  @media (max-width: 760px) {
    .cd {
      --fs-12: 13px;
    }

    .act {
      min-height: 44px;
      height: auto;
      font-size: 15px;
    }

    .hist {
      height: 140px;
    }
  }
</style>
