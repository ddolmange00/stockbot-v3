<script lang="ts">
  /**
   * 자동매매 · 복기·검증 · 목표 측정 — `plan/impl/TRADING-PIPELINE.md` §16(리드 46 2026-10-13 · 정민님 목표 주 10–30 %).
   * 원천 = `ui.runtime_measure.v1`(요청 때 읽음, 시장 하나). 주간 수익과 목표 밴드 · 큰 수익 몇 건의 몫 · R 통계(주·축) ·
   * 재보정 잠금 · 용량 기록 · 놓친 급등주. 값·밴드 판정·문장은 서버 그대로 — 화면은 배치와 단위 표기만(UI 는 판정하지 않는다).
   * 값이 없는 칸은 서버 사유를 그 자리에(SB-52), 0 으로 그리지 않는다.
   */
  import { demandTopics, desk, requestRuntime } from '../../data/client.svelte';
  import type { FetchError } from '../../data/protocol';
  import type { RuntimeMarket } from '../../data/runtime';
  import { MEASURE_AXES, type MeasureAxis, type RStatRow, type RuntimeMeasureEnvelope } from '../../data/runtimeMeasure';
  import { say } from '../../glossary';
  import { NO_REASON } from '../../blank';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Absent from '../../widgets/state/Absent.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Section from './Section.svelte';

  let { market }: { market: RuntimeMarket } = $props();

  $effect(() => demandTopics('auto-measure', ['runtimeAccountKr', 'runtimeAccountUs']));

  let env = $state.raw<RuntimeMeasureEnvelope | null>(null);
  let error = $state<FetchError | null>(null);
  let loading = $state(false);
  let seq = 0;

  // 장부가 바뀌면(체결·봉인) 다시 읽는다 — 폴링 없음.
  const trigger = $derived(
    `${market}|${(market === 'KR' ? desk.runtimeAccountKr : desk.runtimeAccountUs).env?.snapshot_id ?? ''}`,
  );

  function load() {
    const mine = ++seq;
    const m = market;
    loading = true;
    void requestRuntime({ kind: 'measure', market: m }).then((outcome) => {
      if (mine !== seq) return;
      loading = false;
      if (outcome.kind === 'error') {
        // 지난 답을 지금처럼 남기지 않는다(검수 G-13).
        env = null;
        error = outcome.error;
        return;
      }
      error = null;
      if (outcome.env.schema === 'ui.runtime_measure.v1') env = outcome.env;
    });
  }

  $effect(() => {
    void trigger;
    load();
  });

  const d = $derived(env !== null && env.data.market === market ? env.data : null);

  const AXIS_LABEL: Record<MeasureAxis, string> = {
    playbook: '플레이북',
    grade: '등급',
    regime: '국면',
    zone: '존 기준',
    sector_heat: '섹터 열기',
    high52w: '52주 위치',
    zone_hold: '존 hold',
  };

  /** 부호 붙은 % 한 자리(서버 값 그대로 — 반올림은 표기만). */
  function pct(n: number): string {
    return `${n > 0 ? '+' : n < 0 ? '−' : ''}${Math.abs(n).toFixed(1)} %`;
  }

  function share(n: number): string {
    return `${n.toFixed(1)} %`;
  }

  function r(n: number): string {
    return `${n > 0 ? '+' : n < 0 ? '−' : ''}${Math.abs(n).toFixed(2)} R`;
  }

  function dir(n: number | null): string {
    return n === null ? '' : n > 0 ? 'dir-up' : n < 0 ? 'dir-down' : '';
  }

  /** 축 값 코드 → 화면 말(재보정 셀·R 축 행). 표지 전 lot·구간 코드는 사전 말, 생산자 원인(MISSING_*)은 원인 코드, 나머지는 서버 값 그대로. */
  function keyText(key: string): string {
    if (key === 'AXIS_NOT_STAMPED') return say('measureCause', key);
    if (key.startsWith('MISSING_')) return `값 없음 · ${key.slice('MISSING_'.length)}`;
    return say('measureBucket', key, key);
  }

  const meta = $derived.by(() => {
    if (!d) return null;
    const last = d.weekly?.rows[0] ?? null;
    if (!last) return { tone: 'muted' as const, text: '주간 기록 없음' };
    if (last.return_pct === null || last.band === null) return { tone: 'muted' as const, text: `${last.week} — 수익률 없음`, tip: last.blank_reason ?? NO_REASON };
    return {
      tone: last.band === 'IN' ? ('ok' as const) : last.band === 'BELOW' ? ('warn' as const) : ('muted' as const),
      text: `${last.week} ${pct(last.return_pct)} · ${say('measureBand', last.band)}`,
    };
  });
</script>

{#snippet stat(row: RStatRow)}
  <span class="num tnum" data-k="표본">{row.n}{#if row.n_without_r}<span class="dim" use:tip={'1R 이 없는 닫힌 lot — 세되 평균하지 않음'}>+{row.n_without_r}</span>{/if}</span>
  <span class="num tnum" data-k="승률">{#if row.win_rate_pct === null}<span class="dim" use:tip={row.win_rate_pct_blank_reason ?? NO_REASON}>—</span>{:else}{share(row.win_rate_pct)}{/if}</span>
  <span class="num tnum {dir(row.mean_r)}" data-k="평균 R">{#if row.mean_r === null}<span class="dim" use:tip={row.mean_r_blank_reason ?? NO_REASON}>—</span>{:else}{r(row.mean_r)}{/if}</span>
  <span class="num tnum" data-k="손익비">{#if row.payoff_ratio === null}<span class="dim" use:tip={row.payoff_ratio_blank_reason ?? NO_REASON}>—</span>{:else}{row.payoff_ratio.toFixed(2)}{/if}</span>
  <span class="num tnum {dir(row.expectancy_r)}" data-k="기대값">{#if row.expectancy_r === null}<span class="dim" use:tip={row.expectancy_r_blank_reason ?? NO_REASON}>—</span>{:else}{r(row.expectancy_r)}{/if}</span>
{/snippet}

<Section dense id="rv-measure" title="목표 측정" meta={meta}>
  {#if error}
    <ErrorState {error} pending={loading} onretry={load} />
  {:else if loading && !d}
    <SkLines lines={4} />
  {:else if d === null}
    <Absent what="목표 측정" reason={null} />
  {:else if d.blank_reason !== null && d.weekly === null}
    <Absent what="목표 측정" reason={d.blank_reason} />
  {:else}
    <!-- 주간 수익 — 목표 밴드 -->
    <h3>주간 수익 <span class="dim">목표 {d.weekly ? `${d.weekly.target_band_pct[0]}–${d.weekly.target_band_pct[1]} %` : ''} · 비용 후</span></h3>
    {#if d.weekly === null}
      <Absent what="주간 수익" reason={d.blank_reason} />
    {:else if d.weekly.rows.length === 0}
      <p class="blank">{d.weekly.blank_reason ?? NO_REASON}</p>
    {:else}
      <ul class="rows">
        {#each d.weekly.rows as w (w.week)}
          <li class="wk">
            <span class="tnum">{w.week}</span>
            <span class="dim tnum">{w.from_date ?? '—'} → {w.to_date}</span>
            {#if w.return_pct === null}
              <span class="dim">{w.blank_reason ?? NO_REASON}</span>
            {:else}
              <span class="tnum {dir(w.return_pct)}">{pct(w.return_pct)}</span>
              {#if w.band}<span class="band band-{w.band}">{say('measureBand', w.band)}</span>{/if}
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
    {#if d.weekly}<p class="basis"><button type="button" class="bi" use:tip={d.weekly.basis}>근거</button></p>{/if}

    <!-- 큰 수익 몇 건의 몫 -->
    <h3>큰 수익의 몫 <span class="dim">상위 1 · 3건</span></h3>
    {#if d.winners === null}
      <Absent what="큰 수익의 몫" reason={d.blank_reason} />
    {:else}
      {@const c = d.winners.cumulative}
      <p class="line">
        누적 · lot {c.n_lots}
        {#if c.top1_share_pct === null || c.top3_share_pct === null}
          · <span class="dim">{c.blank_reason ?? NO_REASON}</span>
        {:else}
          · 상위 1 <span class="tnum">{share(c.top1_share_pct)}</span> · 상위 3 <span class="tnum">{share(c.top3_share_pct)}</span>
        {/if}
      </p>
      {#if d.winners.weekly.rows === null}
        <p class="dim">주별 — {d.winners.weekly.blank_reason ?? NO_REASON}</p>
      {:else if d.winners.weekly.rows.length}
        <ul class="rows">
          {#each d.winners.weekly.rows as w (w.week)}
            <li class="wk">
              <span class="tnum">{w.week}</span>
              <span class="dim">lot {w.n_lots}</span>
              {#if w.top1_share_pct === null || w.top3_share_pct === null}
                <span class="dim">{w.blank_reason ?? NO_REASON}</span>
              {:else}
                <span class="tnum">상위 1 {share(w.top1_share_pct)} · 상위 3 {share(w.top3_share_pct)}</span>
              {/if}
            </li>
          {/each}
        </ul>
      {/if}
      <p class="basis"><button type="button" class="bi" use:tip={d.winners.basis}>근거</button></p>
    {/if}

    <!-- R 통계 -->
    <h3>R 통계 <span class="dim">닫힌 스윙 lot · 1R</span></h3>
    {#if d.r_stats === null}
      <Absent what="R 통계" reason={d.blank_reason} />
    {:else}
      {@const rs = d.r_stats}
      <div class="grid" role="table" aria-label="R 통계">
        <div class="gr head" role="row">
          <span role="columnheader">구분</span><span class="num" role="columnheader">표본</span><span class="num" role="columnheader">승률</span>
          <span class="num" role="columnheader">평균 R</span><span class="num" role="columnheader">손익비</span><span class="num" role="columnheader">기대값</span>
        </div>
        <div class="gr all" role="row"><span class="gn">전체</span>{@render stat(rs.all)}</div>
        {#each MEASURE_AXES as axis (axis)}
          {#each rs.axes[axis] as row (row.key)}
            <div class="gr" role="row"><span class="gn"><span class="dim">{AXIS_LABEL[axis]}</span> {keyText(row.key)}</span>{@render stat(row)}</div>
          {/each}
        {/each}
        {#if rs.weekly_blank_reason}
          <p class="dim">주별 — {rs.weekly_blank_reason}</p>
        {:else}
          {#each rs.weekly as row (row.key)}
            <div class="gr" role="row"><span class="gn tnum"><span class="dim">주</span> {row.key}</span>{@render stat(row)}</div>
          {/each}
        {/if}
      </div>
      <p class="basis"><button type="button" class="bi" use:tip={rs.basis}>근거</button></p>
    {/if}

    <!-- 재보정 — 잠금 -->
    <h3>재보정 <span class="dim">잠금 · 칸마다 표본 {d.recalibration?.min_n ?? ''}건</span></h3>
    {#if d.recalibration === null}
      <Absent what="재보정" reason={d.blank_reason} />
    {:else}
      {@const rc = d.recalibration}
      {#if rc.cells.length === 0}
        <p class="blank">R 이 있는 닫힌 lot 없음 — 칸 없음</p>
      {:else}
        <ul class="rows">
          {#each rc.cells as cell (`${cell.playbook}|${cell.regime}`)}
            <li class="wk">
              <span>{keyText(cell.playbook)} · {keyText(cell.regime)}</span>
              <span class="tnum">{cell.n}/{rc.min_n}</span>
              <span class="dim">{cell.eligible ? '표본 충족' : '표본 부족'}</span>
            </li>
          {/each}
        </ul>
      {/if}
      <p class="line">
        단계 상한 {#each rc.step_caps as cap, i (cap.confidence)}{#if i} · {/if}{say('measureConfidence', cap.confidence)} ±{cap.cap}{/each}
        · 등록된 재보정 탐색 <span class="tnum">{rc.searches}</span>
      </p>
      <p class="basis"><button type="button" class="bi" use:tip={`${rc.step_caps_source} · ${rc.searches_basis}`}>근거</button></p>
    {/if}

    <!-- 용량 — 기록 전용 -->
    <h3>용량 <span class="dim">기록 전용</span></h3>
    {#if d.capacity === null}
      <Absent what="용량" reason={d.blank_reason} />
    {:else}
      {@const cap = d.capacity}
      {#if cap.lake_blank_reason}<p class="dim">호가 깊이 — {cap.lake_blank_reason}</p>{/if}
      {#if cap.rows.length === 0}
        <p class="blank">이 시장에 사이징된 결정 없음</p>
      {:else}
        <ul class="rows">
          {#each cap.rows as w (w.week)}
            <li class="wk">
              <span class="tnum">{w.week}</span>
              <span class="tnum">결정 {w.sized}</span>
              <span class="tnum">ADV 묶임 {#if w.adv_binding_pct === null}<span class="dim" use:tip={w.adv_binding_pct_blank_reason ?? NO_REASON}>—</span>{:else}{share(w.adv_binding_pct)}{/if}</span>
              <span class="tnum">5단 대비 {#if w.qty_over_ask5_pct_median === null}<span class="dim" use:tip={w.qty_over_ask5_pct_median_blank_reason ?? NO_REASON}>—</span>{:else}{share(w.qty_over_ask5_pct_median)}{/if}</span>
              <span class="tnum">10단 대비 {#if w.qty_over_ask10_pct_median === null}<span class="dim" use:tip={w.qty_over_ask10_pct_median_blank_reason ?? NO_REASON}>—</span>{:else}{share(w.qty_over_ask10_pct_median)}{/if}</span>
              {#if w.depth_gaps.length}
                <span class="dim">{#each w.depth_gaps as g, i (g.code)}{#if i} · {/if}{say('measureCause', g.code, g.code)} {g.n}{/each}</span>
              {/if}
            </li>
          {/each}
        </ul>
      {/if}
      <p class="basis"><button type="button" class="bi" use:tip={cap.basis}>근거</button></p>
    {/if}

    <!-- 놓친 급등주(§16 B) — 분모 = 러너가 돈 세션의 급등 종목, 포착 = 그날 진입 또는 보유 -->
    <h3>급등주 포착 <span class="dim">기준 {d.capture?.threshold_pct !== null && d.capture?.threshold_pct !== undefined ? `+${d.capture.threshold_pct} %` : ''} 이상 · 포착 = 진입·보유</span></h3>
    {#if d.capture === null}
      <Absent what="급등주 포착" reason={d.blank_reason} />
    {:else if d.capture.cumulative === null}
      <p class="blank">{d.capture.blank_reason ?? NO_REASON}</p>
    {:else}
      {@const c = d.capture.cumulative}
      <p class="line">
        최근 {c.sessions}세션 · 급등 {c.movers}{#if c.not_seen}<span class="dim" use:tip={'러너가 돌지 않은 세션의 급등 종목 — 분모에서 뺌'}>(러너 미가동 {c.not_seen})</span>{/if}
        · 포착 {#if c.caught_pct === null}<span class="dim" use:tip={c.caught_pct_blank_reason ?? NO_REASON}>—</span>{:else}<span class="tnum">{share(c.caught_pct)}</span> <span class="dim tnum">({c.caught}/{c.seen})</span>{/if}
        · 진입 대기 이상 {#if c.watch_pct === null}<span class="dim" use:tip={c.watch_pct_blank_reason ?? NO_REASON}>—</span>{:else}<span class="tnum">{share(c.watch_pct)}</span>{/if}
        · 후보 이상 {#if c.candidate_pct === null}<span class="dim" use:tip={c.candidate_pct_blank_reason ?? NO_REASON}>—</span>{:else}<span class="tnum">{share(c.candidate_pct)}</span>{/if}
      </p>
      {#if c.top_causes.length}
        <ul class="rows">
          {#each c.top_causes as cause (cause.cause_source + cause.cause_code)}
            <li class="wk"><span class="dim">{say('captureSource', cause.cause_source, cause.cause_source)}</span> <span>{cause.cause_code}</span> <span class="tnum">{cause.n}</span></li>
          {/each}
        </ul>
      {/if}
      {#if d.capture.weekly && d.capture.weekly.length}
        <ul class="rows">
          {#each d.capture.weekly as w (w.week)}
            <li class="wk">
              <span class="tnum">{w.week}</span>
              <span class="dim">급등 {w.movers}</span>
              {#if w.caught_pct === null}<span class="dim">{w.caught_pct_blank_reason ?? NO_REASON}</span>{:else}<span class="tnum">포착 {share(w.caught_pct)} ({w.caught}/{w.seen})</span>{/if}
            </li>
          {/each}
        </ul>
      {/if}
      {#if d.capture.latest}
        {@const latest = d.capture.latest}
        <p class="line">{latest.session} 급등 종목 {latest.rows_total_count}{#if latest.rows.length < latest.rows_total_count}<span class="dim"> (큰 순 {latest.rows.length})</span>{/if}</p>
        <ul class="rows">
          {#each latest.rows as m (m.instrument_id)}
            <li class="wk">
              <span class="tnum">{m.instrument_id}</span>
              <span class="tnum {dir(m.change_pct)}">{pct(m.change_pct)}</span>
              <span>{say('captureStage', m.stage, m.stage)}</span>
              {#if m.cause_code}<span class="dim" use:tip={m.cause_detail ?? m.reasons.cause_detail ?? NO_REASON}>{say('captureSource', m.cause_source, m.cause_source ?? '')} · {m.cause_code}</span>{/if}
              {#if m.nearest_setup}<span class="dim">가까운 셋업 {m.nearest_setup}{#if m.nearest_distance_atr !== null} · {m.nearest_distance_atr.toFixed(2)} ATR{/if}</span>{/if}
            </li>
          {/each}
        </ul>
      {/if}
      <p class="basis"><button type="button" class="bi" use:tip={`${d.capture.basis}${d.capture.rule ? ` · 규칙 ${d.capture.rule}` : ''}`}>근거</button></p>
    {/if}

    {#if d.limits.length}
      <ul class="limits">
        {#each d.limits as l (l.code)}<li>{l.text}</li>{/each}
      </ul>
    {/if}
    <p class="basis"><button type="button" class="bi" use:tip={`규칙 ${d.rule}${d.account_id ? ` · 계좌 ${d.account_id}` : ''}${d.currency ? ` · ${d.currency}` : ''}`}>근거</button></p>
  {/if}
</Section>

<style>
  h3 {
    margin: 14px 0 6px;
    font-size: var(--fs-13);
    font-weight: 600;
  }

  .dim {
    color: var(--ink3);
  }

  .blank,
  .line {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .basis {
    margin-top: 4px;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .rows {
    display: grid;
    gap: 2px;
    padding: 0;
    list-style: none;
  }

  .wk {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    font-size: var(--fs-13);
  }

  .band {
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .band-IN {
    color: var(--ink);
    font-weight: 600;
  }

  .grid {
    display: grid;
    gap: 2px;
  }

  .gr {
    display: grid;
    grid-template-columns: minmax(10em, 1.6fr) repeat(5, minmax(5em, 1fr));
    gap: 6px;
    padding: 3px 0;
    border-top: 1px solid var(--line);
    font-size: var(--fs-13);
  }

  .gr.head {
    border-top: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .gr.all .gn {
    font-weight: 600;
  }

  .num {
    text-align: right;
  }

  .limits {
    margin-top: 10px;
    padding-left: 1.1em;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  @media (max-width: 1100px) {
    .gr.head {
      display: none;
    }

    /* 좁은 화면 — 한 행 = 이름 한 줄 + 이름표 붙은 수치 칸들(가로 넘침 없음). */
    .gr {
      grid-template-columns: repeat(auto-fill, minmax(7em, 1fr));
    }

    .gr .gn {
      grid-column: 1 / -1;
    }

    .gr > span[data-k] {
      text-align: left;
      font-size: var(--fs-12);
    }

    .gr > span[data-k]::before {
      content: attr(data-k) ' ';
      color: var(--ink3);
    }
  }

  .bi {
    padding: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
    background: none;
    border: 0;
    border-bottom: 1px dotted var(--line2);
    cursor: help;
  }
</style>
