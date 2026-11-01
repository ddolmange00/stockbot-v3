<script lang="ts">
  /**
   * 지표 판정 표(요약 탭 — 정민님 10-19 확정 시안): 맨 위 한 줄 = 섹터 판정 건수(유리 · 중립 · 불리 — 생산자 판정을 센 것뿐),
   * 표 = 지표 · 값 · 섹터 중앙 · 섹터 안 위치(점 · 백분위) · 판정 · 자기 n년 중앙 · n년 대비(위치 · 판정).
   * 값 · 중앙값 · 백분위 · 위치 · 판정은 생산자 `metric_evaluations.v1` 그대로 — 화면은 새 판정을 만들지 않는다. 비교 못 한 칸은 짧은 말 + 사유 툴팁.
   * 차트 사실(이동평균 대비 · 252세션 위치 · 3년 고점 대비 하락)은 수급·주주 탭의 추세 · 가격 위치 줄에 한 번만.
   * 폰(≤ 760px, 정민님 10-26 — 일곱 칸 표가 390px 에서 이름 칸이 0 으로 줄어 이름과 값이 겹치던 결함): 지표마다 한 행(`PhoneRow` —
   * 지표 이름 | 판정(큰 글자, 판정이 없으면 값) · 회색 줄 = 값 · 섹터 중앙). 누르면 아래 시트에 표 한 행의 칸 전부(값 · 섹터 중앙 · 섹터 안
   * 위치 · 판정 · 자기 n년 중앙 · n년 대비) — 비교 못 한 칸은 그 사유를 값 자리에.
   */
  import type { MetricComparison, MetricEvaluation, OverviewBody } from '../../data/instrument';
  import { say } from '../../glossary';
  import Sheet from '../../shell/Sheet.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import FactList, { type Fact } from '../../widgets/FactList.svelte';
  import PhoneHead from '../../widgets/PhoneHead.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import PhoneTrack from '../../widgets/PhoneTrack.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import SourceNote from './SourceNote.svelte';
  import { kstShort, metricValueText, numberText } from './view';

  let { body, pioHref = null }: { body: OverviewBody | null; /** 실적·밸류 탭의 피오트로스키 9항목(3×3) 주소. */ pioHref?: string | null } = $props();

  /** 가격 위치 줄(수급·주주 탭)이 이미 그리는 지표 — 같은 사실을 두 번 그리지 않는다. */
  const ELSEWHERE = new Set(['drawdown_from_close_pct']);
  const evals = $derived(body?.metric_evaluations ?? null);
  const metrics = $derived((evals?.metrics ?? []).filter((m) => !ELSEWHERE.has(m.metric)));
  const gap = $derived(body?.gaps.find((g) => g.field === 'metric_evaluations')?.reason ?? null);
  /** 피오트로스키 관측 점수(머리 응답 `piotroski` — 9항목 중 관측한 항목만 센 생산자 값). 비교 판정이 비어도 점수는 보인다. */
  const pio = $derived(body?.piotroski && body.piotroski.f_score !== null && body.piotroski.coverage !== null ? body.piotroski : null);
  const label = (key: string): string => (key === 'piotroski_f_score' ? '피오트로스키' : key === 'revenue_yoy_pct' ? '매출 증가율(전년 대비)' : say('metric', key, key));
  const ready = (c: MetricComparison | null): c is MetricComparison => c !== null && c.status === 'READY' && c.position !== null;
  /** 섹터 판정 건수 — 생산자 판정 코드를 센 것(새 판정 아님). */
  const tally = $derived.by(() => {
    const n = { FAVORABLE: 0, NEUTRAL: 0, UNFAVORABLE: 0 };
    for (const m of metrics) {
      const v = ready(m.sector) ? m.sector.verdict : null;
      if (v === 'FAVORABLE' || v === 'NEUTRAL' || v === 'UNFAVORABLE') n[v] += 1;
    }
    return n;
  });
  const years = $derived(metrics.find((m) => ready(m.self_history))?.self_history?.sample ?? null);
  /** 자기 n년 대비 판정 건수 — 섹터 비교가 하나도 없을 때 요약 줄이 세는 쪽(생산자 판정 코드를 센 것, 새 판정 아님). */
  const selfTally = $derived.by(() => {
    const n = { FAVORABLE: 0, NEUTRAL: 0, UNFAVORABLE: 0 };
    for (const m of metrics) {
      const v = ready(m.self_history) ? m.self_history.verdict : null;
      if (v === 'FAVORABLE' || v === 'NEUTRAL' || v === 'UNFAVORABLE') n[v] += 1;
    }
    return n;
  });
  const sum = (t: { FAVORABLE: number; NEUTRAL: number; UNFAVORABLE: number }) => t.FAVORABLE + t.NEUTRAL + t.UNFAVORABLE;
  /**
   * 섹터 비교가 한 지표라도 있는가 — 하나도 없으면 PC 표의 섹터 세 칸(섹터 중앙 · 섹터 안 위치 · 판정)을 그리지 않고 "섹터 비교 없음" 을 요약 줄에
   * 한 번만(사유 = 서버 사유를 겹치지 않게 모아 툴팁), 폰 행 회색 줄도 그 말을 되풀이하지 않는다 — 열두 행마다 "섹터 비교 불가" 와 빈 세 칸이던
   * 결함(11-01 화면 검수).
   */
  const anySector = $derived(metrics.some((m) => ready(m.sector)));
  /** 자기 n년 중앙값이 한 지표라도 있는가 — 없으면 그 칸도 그리지 않는다(빈 칸 열). */
  const anySelfMedian = $derived(metrics.some((m) => ready(m.self_history) && m.self_history.median !== null));
  /** PC 표 칸 — 지표 · 값 · (섹터 중앙 · 섹터 안 위치 · 판정) · (자기 n년) · n년 대비. 전부 빈 칸 열은 뺀다. */
  const gridCols = $derived(
    ['minmax(0, max-content)', 'auto', ...(anySector ? ['auto', 'minmax(170px, max-content)', 'auto'] : []), ...(anySelfMedian ? ['auto'] : []), 'auto'].join(' '),
  );
  const sectorWhyAll = $derived([...new Set(metrics.map((m) => m.sector?.blank_reason).filter((r): r is string => !!r))].join(' · ') || null);
  /**
   * 요약 줄이 세는 비교 — 섹터 판정이 하나라도 있으면 섹터, 없으면 자기 n년 대비(그것도 없으면 요약 줄 없음). 두 비교를 섞어 세지 않는다 —
   * 섹터 비교가 없는데 "불리 0 · 중립 0 · 유리 0" 을 섹터 이름으로 보이던 결함(11-01 화면 검수).
   */
  const summary = $derived.by((): { tally: { FAVORABLE: number; NEUTRAL: number; UNFAVORABLE: number }; cap: string; pc: string } | null => {
    if (sum(tally) > 0) return { tally, cap: '같은 섹터 기업과 비교', pc: '섹터 비교' };
    if (sum(selfTally) > 0) return { tally: selfTally, cap: `섹터 비교 없음 · 자기 ${years ?? '—'}년 대비`, pc: `자기 ${years ?? '—'}년 대비 — 섹터 비교 없음` };
    return null;
  });
  const tone = (v: string | null) => (v === 'FAVORABLE' ? 'good' : v === 'UNFAVORABLE' ? 'bad' : 'mid');
  function sectorTip(c: MetricComparison): string {
    const span = c.peer_as_of_min && c.peer_as_of_max ? `동료 기준 ${kstShort(c.peer_as_of_min)} ~ ${kstShort(c.peer_as_of_max)}` : null;
    return [c.group ? `비교군 ${c.group} ${c.sample ?? '—'}종목` : null, c.rank_high !== null ? `큰 값 순 ${c.rank_high}위` : null, span].filter(Boolean).join(' · ');
  }
  function selfTip(c: MetricComparison): string {
    return c.periods.map((p, i) => `${p ?? '—'} ${c.values[i] === null || c.values[i] === undefined ? '—' : numberText(c.values[i])}`).join(' · ');
  }

  const phone = $derived(viewport.narrow);
  const verdictTone = (v: string | null): 'up' | 'down' | null => (v === 'FAVORABLE' ? 'up' : v === 'UNFAVORABLE' ? 'down' : null);

  /**
   * 폰 묶음(10-27 폰 시안 — 지표 8개가 한 화면): 재무 지표를 읽는 관례 묶음(가치 · 수익성 · 성장 · 안정성)으로 머리만 나눈다.
   * 판정이 아니라 지표 이름의 분류다 — 사전에 없는 지표는 '기타'.
   */
  const GROUP: Record<string, string> = {
    per: '가치',
    pbr: '가치',
    roa_pct: '수익성',
    operating_margin_pct: '수익성',
    gross_margin_pct: '수익성',
    revenue_yoy_pct: '성장',
    debt_ratio_pct: '안정성',
    current_ratio_pct: '안정성',
    interest_coverage: '안정성',
    piotroski_f_score: '종합 점수',
    market_cap: '규모 · 변동성',
    realized_vol_annual_pct: '규모 · 변동성',
  };
  const GROUP_ORDER = ['가치', '수익성', '성장', '안정성', '종합 점수', '규모 · 변동성', '기타'];
  const groups = $derived.by(() => {
    const by = new Map<string, MetricEvaluation[]>();
    for (const m of metrics) {
      const g = GROUP[m.metric] ?? '기타';
      by.set(g, [...(by.get(g) ?? []), m]);
    }
    return GROUP_ORDER.filter((g) => by.has(g)).map((g) => ({ title: g, metrics: by.get(g)! }));
  });
  const VERDICTS = ['UNFAVORABLE', 'NEUTRAL', 'FAVORABLE'] as const;
  /** 값이 비어 판정에 들지 못한 지표 수(요약 줄의 '값 없음'). */
  const noValue = $derived(metrics.filter((m) => m.value === null && !(m.metric === 'piotroski_f_score' && pio)).length);
  /** 요약 띠 — 판정 하나에 칸 하나(불리 → 중립 → 유리 → 값 없음 순). 생산자 판정을 센 것뿐. */
  const stripe = $derived(
    summary
      ? [
          ...Array<string>(summary.tally.UNFAVORABLE).fill('down'),
          ...Array<string>(summary.tally.NEUTRAL).fill('mid'),
          ...Array<string>(summary.tally.FAVORABLE).fill('up'),
          ...Array<string>(noValue).fill('none'),
        ]
      : [],
  );
  /** 요약 줄에서 크게 쓸 판정 — 건수가 가장 많은 쪽(같으면 불리 · 중립 · 유리 순). */
  const lead = $derived.by(() => {
    const t = summary?.tally ?? tally;
    return t.UNFAVORABLE >= t.NEUTRAL && t.UNFAVORABLE >= t.FAVORABLE ? 'UNFAVORABLE' : t.NEUTRAL >= t.FAVORABLE ? 'NEUTRAL' : 'FAVORABLE';
  });
  /** 백분위 → 섹터 안 자리 말("상위 26%" · "하위 10%"). 백분위 = 비교군 안에서 이 값보다 작은 비율(생산자). */
  const place = (p: number) => (p >= 50 ? `상위 ${Math.max(1, Math.round(100 - p))}%` : `하위 ${Math.max(1, Math.round(p))}%`);

  /** 폰 행 — 오른쪽 = 값(판정 색), 회색 줄 = 섹터 중앙 · 섹터 안 자리(비교 못 했으면 그 말), 가운데 = 위치 트랙. */
  function phoneRow(m: MetricEvaluation): { value: string | null; tone: 'up' | 'down' | null; line: string; pos: number | null } {
    const s = ready(m.sector) ? m.sector : null;
    const h = ready(m.self_history) ? m.self_history : null;
    if (m.value === null && m.metric === 'piotroski_f_score' && pio) return { value: `${pio.f_score}/${pio.coverage}`, tone: null, line: `충족 · 9항목 중 ${pio.coverage} 관측`, pos: null };
    if (m.value === null) return { value: null, tone: null, line: m.blank_reason ?? '값 없음', pos: null };
    const v = metricValueText(m.value, m.unit);
    if (s) {
      const parts = [s.median !== null ? `중앙 ${metricValueText(s.median, m.unit)}` : null, s.percentile !== null ? place(s.percentile) : null].filter(Boolean);
      return { value: v, tone: verdictTone(s.verdict), line: parts.length ? parts.join(' · ') : '섹터 비교', pos: s.percentile };
    }
    // 섹터 비교가 어느 지표에도 없으면 그 말은 요약 줄에 한 번 — 행에는 자기 n년 대비만.
    const sec = anySector ? '섹터 비교 불가' : null;
    const self = h?.verdict ? `${years ?? '—'}년 대비 ${say('metricVerdict', h.verdict)}` : anySector ? null : '이력 비교 불가';
    return { value: v, tone: null, line: [sec, self].filter(Boolean).join(' · '), pos: null };
  }

  /** 시트 — 표 한 행의 칸 전부(비교 못 한 칸은 사유를 값 자리에). */
  function facts(m: MetricEvaluation): Fact[] {
    const s = ready(m.sector) ? m.sector : null;
    const h = ready(m.self_history) ? m.self_history : null;
    const why = m.blank_reason ?? gap ?? '판정 블록에 값 없음';
    const sectorWhy = m.sector?.blank_reason ?? '섹터 비교 불가';
    const selfWhy = m.self_history?.blank_reason ?? '이력 비교 불가';
    const out: Fact[] = [];
    if (m.value === null && m.metric === 'piotroski_f_score' && pio) out.push({ label: '값', value: `${pio.f_score}/${pio.coverage} 충족 · 9항목 중 ${pio.coverage} 관측`, hint: m.blank_reason ?? gap ?? null });
    else out.push({ label: '값', value: m.value === null ? null : metricValueText(m.value, m.unit), why });
    if (m.value === null) return out;
    // 비교를 못 한 쪽은 사유 한 줄(같은 사유를 칸마다 되풀이하지 않는다).
    if (s)
      out.push(
        { label: '섹터 중앙', value: s.median !== null ? metricValueText(s.median, m.unit) : null, why: '섹터 중앙값 없음' },
        { label: '섹터 안 위치', value: s.percentile !== null ? `백분위 ${s.percentile}` : null, why: '백분위 없음', hint: sectorTip(s) },
        { label: '판정', value: s.verdict ? say('metricVerdict', s.verdict) : null, why: '방향 규칙이 없는 지표', tone: verdictTone(s.verdict) },
      );
    else out.push({ label: '섹터 비교', value: null, why: sectorWhy });
    if (h)
      out.push(
        { label: `${years ?? '—'}년 중앙`, value: h.median !== null ? metricValueText(h.median, m.unit) : null, why: '중앙값 없음', hint: selfTip(h) },
        {
          label: `${years ?? '—'}년 대비`,
          value: [say('metricPosition', h.position ?? ''), h.verdict ? say('metricVerdict', h.verdict) : null].filter(Boolean).join(' · '),
          tone: verdictTone(h.verdict),
          hint: selfTip(h),
        },
      );
    else out.push({ label: '이력 비교', value: null, why: selfWhy });
    return out;
  }

  let picked = $state.raw<MetricEvaluation | null>(null);
  let sheetOpen = $state(false);
  function openSheet(m: MetricEvaluation) {
    picked = m;
    sheetOpen = true;
  }
</script>

{#if metrics.length}
  {#if phone}
    {#if summary}
      {@const t = summary.tally}
      <div class="psum">
        <span class="pcap" use:tip={anySector ? null : sectorWhyAll}>{summary.cap}{#if evals?.as_of} · {kstShort(evals.as_of)} 기준{/if}</span>
        <p class="pbig">
          {#each VERDICTS as v (v)}
            <span class:lead={lead === v} class:good={v === 'FAVORABLE' && t[v] > 0} class:bad={v === 'UNFAVORABLE' && t[v] > 0} class:zero={t[v] === 0}
              >{say('metricVerdict', v)} {t[v]}</span
            >
          {/each}
          {#if noValue}<span class="zero">값 없음 {noValue}</span>{/if}
        </p>
        <div class="stripe" aria-hidden="true">{#each stripe as t, i (i)}<i class={t}></i>{/each}</div>
      </div>
    {:else if !anySector}
      <p class="pcap none" use:tip={sectorWhyAll}>섹터 비교 없음</p>
    {/if}
    <div class="plist">
      {#each groups as g, gi (g.title)}
        <PhoneHead level="group" title={g.title} aside={gi === 0 && anySector ? '섹터 안 위치 · 가운데 = 중앙값' : null} />
        {#each g.metrics as m (m.metric)}
          {@const pr = phoneRow(m)}
          <PhoneRow title={label(m.metric)} line={pr.line} value={pr.value} valueTone={pr.tone} label="{label(m.metric)} 자세히" onopen={() => openSheet(m)}>
            {#snippet visual()}
              {#if pr.pos !== null}<PhoneTrack pos={pr.pos} tone={pr.tone} label="섹터 안 백분위 {pr.pos}" />{/if}
            {/snippet}
          </PhoneRow>
        {/each}
      {/each}
    </div>
  {:else}
  {#if summary}
  {@const t = summary.tally}
  <p class="tally">
    <span class="good">유리 {t.FAVORABLE}</span> · <span class="mid">중립 {t.NEUTRAL}</span> · <span class="bad">불리 {t.UNFAVORABLE}</span>
    <span class="cap" use:tip={anySector ? null : sectorWhyAll}>{summary.pc}</span>
  </p>
  {:else if !anySector}
  <p class="tally none"><span class="cap" use:tip={sectorWhyAll}>섹터 비교 없음</span></p>
  {/if}
  <!-- 섹터 비교가 어느 지표에도 없으면 섹터 세 칸을, 자기 n년 중앙값이 하나도 없으면 그 칸을 그리지 않는다(섹터 사유는 위 요약 줄에 한 번). -->
  <div class="tbl" style:grid-template-columns={gridCols} role="table" aria-label="지표 판정">
    <div class="tr" role="row">
      <span class="th l" role="columnheader">지표</span>
      <span class="th" role="columnheader">값</span>
      {#if anySector}
        <span class="th" role="columnheader">섹터 중앙</span>
        <span class="th l pos" role="columnheader">섹터 안 위치</span>
        <span class="th" role="columnheader">판정</span>
      {/if}
      {#if anySelfMedian}<span class="th" role="columnheader">자기 {years ?? '—'}년</span>{/if}
      <span class="th" role="columnheader">{years ?? '—'}년 대비</span>
    </div>
    {#each metrics as m (m.metric)}
      {@const s = ready(m.sector) ? m.sector : null}
      {@const h = ready(m.self_history) ? m.self_history : null}
      <div class="tr" role="row">
        <span class="td l" role="cell">{#if m.metric === 'piotroski_f_score' && pioHref}<a class="go" href={pioHref}>{label(m.metric)}</a>{:else}{label(m.metric)}{/if}</span>
        {#if m.value === null && m.metric === 'piotroski_f_score' && pio}
          <span class="td span" role="cell" use:tip={m.blank_reason ?? gap ?? null}
            ><a class="go" href={pioHref ?? undefined}><b class="tnum">{pio.f_score}/{pio.coverage}</b> 충족 · 9항목 중 {pio.coverage} 관측</a></span
          >
        {:else if m.value !== null}
          <span class="td tnum v" role="cell">{metricValueText(m.value, m.unit)}</span>
          {#if anySector}
          <span class="td tnum dim" role="cell">{s && s.median !== null ? metricValueText(s.median, m.unit) : ''}</span>
          <span class="td l pos" role="cell">
            {#if s && s.percentile !== null}
              <span class="dot" use:tip={sectorTip(s)}>
                <svg width="104" height="10" viewBox="0 0 104 10" role="img" aria-label="섹터 안 백분위 {s.percentile}">
                  <line x1="2" x2="102" y1="5" y2="5" />
                  <line class="mid" x1="52" x2="52" y1="1" y2="9" />
                  <circle class={tone(s.verdict)} cx={2 + s.percentile} cy="5" r="3" />
                </svg>
                <span class="tnum dim">백분위 {s.percentile}</span>
              </span>
            {:else}
              <span class="dim" use:tip={m.sector?.blank_reason ?? null}>섹터 비교 불가</span>
            {/if}
          </span>
          <span class="td verdict {tone(s?.verdict ?? null)}" role="cell">{s?.verdict ? say('metricVerdict', s.verdict) : ''}</span>
          {/if}
          {#if anySelfMedian}<span class="td tnum dim" role="cell">{#if h && h.median !== null}<span use:tip={selfTip(h)}>{metricValueText(h.median, m.unit)}</span>{/if}</span>{/if}
          <span class="td" role="cell">
            {#if h}
              <span use:tip={selfTip(h)}>{say('metricPosition', h.position ?? '')}{#if h.verdict}<b class="vd {tone(h.verdict)}">{say('metricVerdict', h.verdict)}</b>{/if}</span>
            {:else if m.self_history?.blank_reason}
              <span class="dim" use:tip={m.self_history.blank_reason}>이력 비교 불가</span>
            {/if}
          </span>
        {:else}
          <span class="td dim span" role="cell" use:tip={m.blank_reason ?? gap ?? '판정 블록에 값 없음'}>{m.blank_reason ?? '값 없음'}</span>
        {/if}
      </div>
    {/each}
  </div>
  {/if}
{/if}
{#if picked}
  {@const m = picked}
  {@const pr = phoneRow(m)}
  <Sheet open={sheetOpen} onclose={() => (sheetOpen = false)} label="{label(m.metric)} 판정">
    {#snippet head()}
      <div class="sh">
        <h3>{label(m.metric)}</h3>
        {#if pr.value !== null}<b class:good={pr.tone === 'up'} class:bad={pr.tone === 'down'}>{pr.value}</b>{/if}
      </div>
    {/snippet}
    <div class="sb">
      <FactList facts={facts(m)} label="{label(m.metric)} 판정 칸" />
      {#if m.metric === 'piotroski_f_score' && pioHref}<a class="go-row" href={pioHref} onclick={() => (sheetOpen = false)}>피오트로스키 9항목 보기</a>{/if}
    </div>
  </Sheet>
{/if}
{#if evals}
  <p class="src">
    <SourceNote
      lines={[
        evals.rule_version ? `판정 규칙 ${evals.rule_version}` : null,
        evals.as_of ? `기준 ${kstShort(evals.as_of)}` : null,
        evals.universe_count !== null ? `비교 모집단 = 같은 시장 분석 종목 ${evals.universe_count}개` : null,
        '위치 = 비교군 안 값의 크기(백분위 67 이상 높음 · 33 이하 낮음) · 판정 = 지표별 방향 규칙(생산자)',
      ]}
    />
  </p>
{:else}
  {#if phone}
    <p class="src">지표 판정 없음 — {gap ?? '서버 응답에 지표 판정이 실리지 않음'}</p>
  {:else}
    <p class="src">지표 판정 블록 없음 — {gap ?? '머리 응답에 metric_evaluations 없음'}</p>
  {/if}
{/if}

<style>
  .tally {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 8px;
    font-size: var(--fs-15);
    font-weight: 700;
  }

  .cap {
    margin-left: 8px;
    font-size: var(--fs-12);
    font-weight: 400;
    color: var(--ink3);
  }

  /* 표(박스 없음, 1px 가로줄) — 내용 폭까지만. */
  .tbl {
    display: grid;
    width: max-content;
    max-width: 100%;
    overflow-x: auto;
    margin-top: 10px;
    font-size: var(--fs-13);
  }

  .tally.none .cap {
    margin-left: 0;
  }

  .tr {
    display: contents;
  }

  .th {
    padding: 6px 8px;
    border-bottom: 1px solid var(--line2);
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    text-align: right;
    white-space: nowrap;
  }

  .td {
    padding: 5px 8px;
    border-bottom: 1px solid var(--line);
    text-align: right;
    white-space: nowrap;
  }

  .th:first-child,
  .td:first-child {
    padding-left: 0;
  }

  .l {
    text-align: left;
  }

  .pos {
    padding-left: 16px;
  }

  .span {
    grid-column: 2 / -1;
    text-align: left;
    white-space: normal;
  }

  .v {
    font-family: var(--f-mono);
    font-weight: 600;
    color: var(--ink);
  }

  .tnum {
    font-family: var(--f-mono);
  }

  .dim {
    color: var(--ink2);
  }

  .dot {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .dot svg line {
    stroke: var(--line2);
    stroke-width: 1;
  }

  .dot .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  circle.good {
    fill: var(--up);
  }

  circle.bad {
    fill: var(--down);
  }

  circle.mid {
    fill: var(--ink3);
  }

  .verdict {
    font-weight: 600;
  }

  .good {
    color: var(--up);
  }

  .bad {
    color: var(--down);
  }

  .mid {
    color: var(--ink3);
  }

  .tally .mid {
    color: var(--ink2);
  }

  .vd {
    margin-left: 6px;
    font-weight: 600;
  }

  a.go {
    color: inherit;
    text-decoration: underline dotted;
    text-underline-offset: 3px;
  }

  a.go:hover {
    color: var(--ink);
  }

  a.go b {
    font-weight: 600;
    color: var(--ink);
  }

  .src {
    margin: 6px 0 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  /* 폰 — 요약(판정 건수 · 판정 띠) 위, 묶음 머리 + 지표마다 한 행(PhoneRow + 위치 트랙) · 누르면 시트. */
  .psum {
    display: grid;
    gap: 6px;
    padding: 4px 0 14px;
    border-bottom: 1px solid var(--line);
  }

  .pcap {
    font-size: 13px;
    color: var(--ink3);
  }

  .pcap.none {
    margin: 0 0 4px;
  }

  .pbig {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 14px;
    margin: 0;
    font-size: 16px;
    color: var(--ink2);
  }

  .pbig .lead {
    font-size: 28px;
    font-weight: 700;
    color: var(--ink);
  }

  .pbig .lead.bad {
    color: var(--down);
  }

  .pbig .lead.good {
    color: var(--up);
  }

  .pbig .zero {
    color: var(--ink3);
  }

  .stripe {
    display: flex;
    gap: 3px;
    margin-top: 4px;
  }

  .stripe i {
    flex: 1 1 0;
    height: 8px;
    border-radius: 2px;
    background: var(--s3);
  }

  .stripe .down {
    background: var(--down);
  }

  .stripe .up {
    background: var(--up);
  }

  .stripe .mid {
    background: var(--ink3);
  }

  .plist {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
  }

  .sh {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 12px;
    width: 100%;
    padding: 0 4px 4px;
  }

  .sh h3 {
    margin: 0;
    font-size: 18px;
    font-weight: 700;
    color: var(--ink);
  }

  .sh b {
    font-size: 18px;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
  }

  .sb {
    padding: 0 16px 24px;
  }

  .go-row {
    display: flex;
    align-items: center;
    min-height: 48px;
    border-top: 1px solid var(--line);
    font-size: 15px;
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  @media (max-width: 760px) {
    .tally {
      font-size: 16px;
    }

    .cap,
    .src {
      font-size: 13px;
    }
  }
</style>
