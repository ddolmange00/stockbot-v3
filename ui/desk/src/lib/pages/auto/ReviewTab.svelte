<script lang="ts">
  /**
   * 자동매매 · 복기·검증 — 대표님(2026-09-27) "국장·미장 각각, 스캔 전략마다 결과·시나리오·포지션 관리 — 어떤 스캔 전략이 나빴는지,
   * 관리가 나빴는지 피드백". 원천 = §18.1 `ui.runtime_review_attribution.v1`(시장 × 전략 × 검출기 × 청산 사유, 요청 때 읽음) +
   * §18 `ui.runtime_review.v1`(세 갈래 모의 체결 · trial · 세션 감사 — 시장 하나일 때) + TRADING-PIPELINE §16
   * `ui.runtime_measure.v1`(목표 측정 — 시장 하나일 때, 요약 바로 아래 `MeasurePanel`).
   * 배치: 시장·기간 → 요약 한 줄 → 목표 측정 · 셋업 성과판(`ui.setup_performance.v1`, 시장 하나일 때) → 피드백(서버 판정 문장 — 표본 게이트 미달은 "표본 부족 n/N") → 전략·검출기 표(한 행 = 전략×검출기)
   * → 고른 행의 상세(AttributionDetail) → 검증 기록. 값·판정·문장은 서버 그대로 — 화면은 배치와 단위 표기만.
   */
  import { demandTopics, desk, requestRuntime } from '../../data/client.svelte';
  import type { FetchError } from '../../data/protocol';
  import type { RuntimeAttributionEnvelope, RuntimeReviewEnvelope } from '../../data/runtime';
  import { tradesOf, type AttrGroup, type EntryPath, type ReviewPeriod, type ReviewScope, type Verdict } from '../../data/attribution';
  import { pairOfKey } from '../../data/setups';
  import { setupName } from '../analysis/setups';
  import { rText, ratioText } from '../../data/valuation';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { NO_REASON, reasonText } from '../../blank';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Absent from '../../widgets/state/Absent.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import GapFold from '../../widgets/state/GapFold.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import Term from '../../widgets/Term.svelte';
  import RowDefects from '../brief/RowDefects.svelte';
  import AttributionDetail from './AttributionDetail.svelte';
  import EntryArms from './EntryArms.svelte';
  import MeasurePanel from './MeasurePanel.svelte';
  import SetupPerformanceBoard from './SetupPerformanceBoard.svelte';
  import { feedbackMeta, gapLabel, gapsIn, shareText } from './ledger';
  import Section from './Section.svelte';
  import { absentShort, decimalDirection, decimalText, moneyText } from './view';

  $effect(() => demandTopics('auto-review', ['runtimeAccountKr', 'runtimeAccountUs']));

  let scope = $state<ReviewScope>('KR');
  let period = $state<ReviewPeriod>('ALL');
  let attr = $state.raw<RuntimeAttributionEnvelope | null>(null);
  let rev = $state.raw<RuntimeReviewEnvelope | null>(null);
  let error = $state<FetchError | null>(null);
  let loading = $state(false);
  let picked = $state<string | null>(null);
  let seq = 0;

  const trigger = $derived(`${scope}|${period}|${desk.runtimeAccountKr.env?.snapshot_id ?? ''}|${desk.runtimeAccountUs.env?.snapshot_id ?? ''}`);

  function load() {
    const mine = ++seq;
    const s = scope;
    loading = true;
    const jobs: Promise<void>[] = [
      requestRuntime({ kind: 'attribution', market: s, period }).then((outcome) => {
        if (mine !== seq) return;
        if (outcome.kind === 'error') {
          error = outcome.error;
          return;
        }
        error = null;
        if (outcome.env.schema === 'ui.runtime_review_attribution.v1') attr = outcome.env;
      }),
    ];
    if (s !== 'ALL') {
      jobs.push(
        requestRuntime({ kind: 'review', market: s }).then((outcome) => {
          if (mine !== seq) return;
          if (outcome.kind === 'error') {
            // 지난 답을 지금처럼 남기지 않는다(검수 G-13) — 오류는 아래 ErrorState 가 보인다.
            rev = null;
            error = outcome.error;
            return;
          }
          if (outcome.env.schema === 'ui.runtime_review.v1') rev = outcome.env;
        }),
      );
    }
    void Promise.all(jobs).then(() => {
      if (mine === seq) loading = false;
    });
  }

  $effect(() => {
    void trigger;
    load();
  });

  const a = $derived(attr !== null && attr.data.market === scope && attr.data.period.code === period ? attr.data : null);
  const d = $derived(scope !== 'ALL' && rev !== null && rev.data.market === scope ? rev.data : null);
  // 고른 시장의 러너 원천이 준비되지 않았으면 검증 기록 칸은 짧은 말만 — 사유 전문은 맨 위 한 줄(2026-10-11 D1).
  const absentLine = $derived.by(() => {
    if (scope === 'ALL') return null;
    const src = (scope === 'KR' ? desk.runtimeAccountKr : desk.runtimeAccountUs).env?.data.runtime_source ?? null;
    return src ? absentShort(src) : null;
  });
  const total = $derived(a?.totals.find((g) => g.key === `${scope}||`) ?? null);
  const rows = $derived(a ? (scope === 'ALL' ? (a.combined ?? []) : a.groups) : []);
  const selected = $derived(rows.find((g) => g.key === picked) ?? rows.find((g) => g.performance.closed > 0) ?? rows[0] ?? null);

  /** 해당(FIRED) 판정 — 경고 먼저, 묶음 이름과 서버 문장. */
  const fired = $derived(
    rows
      .flatMap((g) => g.verdicts.filter((v) => v.status === 'FIRED').map((v) => ({ g, v })))
      .sort((x, y) => (x.v.severity === y.v.severity ? 0 : x.v.severity === 'WARN' ? -1 : 1)),
  );
  /** 합계 행의 표본 게이트(판정마다 표본 종류가 다르다) — 같은 표본은 한 번만. */
  const gates = $derived.by(() => {
    if (!total) return [];
    const seen = new Set<string>();
    return total.verdicts.filter((v) => (seen.has(v.sample) ? false : (seen.add(v.sample), true)));
  });

  function pathText(p: EntryPath): string {
    if (p.kind === 'DETECTOR') return say('detector', p.code, p.code);
    if (p.kind === 'DISCOVERY_AXIS') return say('discoveryAxis', p.code, p.code);
    if (p.kind === 'SETUP') {
      // STR-31 셋업 후보 — 경로 = 그 셋업 쌍(서버 코드), 이름은 용어집 말.
      const pair = pairOfKey(p.code);
      return pair ? setupName(pair) : p.code;
    }
    // UNKNOWN — 서버 사유는 이름 옆 i 표지가 말한다(사유가 없을 때만 여기서 그렇다고).
    return p.blank_reason ? '경로 판정 불가' : `경로 판정 불가 — ${NO_REASON}`;
  }

  function groupName(g: AttrGroup): string {
    return `${say('strategy', g.strategy_id, g.strategy_id)} · ${pathText(g.path)}`;
  }

  function badges(g: AttrGroup): Verdict[] {
    return g.verdicts.filter((v) => v.status === 'FIRED');
  }

  function stamp(iso: string | null): string {
    return iso ? kstStamp(iso, now.minute) : '—';
  }

  function nameOf(r: { name: string | null; symbol: string | null; instrument_id: string }): string {
    return r.name ?? r.symbol ?? r.instrument_id;
  }

  function short(hash: string | null): string {
    return hash ? hash.slice(0, 12) : '—';
  }

  const periodText = $derived(
    a ? a.period.dates.map((x) => `${say('reviewScope', x.market, x.market)} ${x.from ?? '처음'} ~ ${x.to ?? '—'}`).join(' · ') : '',
  );
</script>

<div class="rv" data-scope={scope}>
  <div class="controls">
    <Segmented
      label="시장"
      options={[
        { id: 'KR', label: '국장' },
        { id: 'US', label: '미장' },
        { id: 'ALL', label: '합산' },
      ]}
      value={scope}
      onchange={(id) => {
        scope = id;
        picked = null;
      }}
    />
    <Segmented
      label="기간"
      options={[
        { id: 'TODAY', label: '오늘' },
        { id: 'WEEK', label: '주' },
        { id: 'MONTH', label: '월' },
        { id: 'ALL', label: '전체' },
      ]}
      value={period}
      onchange={(id) => (period = id)}
    />
    {#if a}
      <!-- 요약(맨 위) — 시장·기간 줄에 붙인 한 줄 -->
    {#if total}
      {@const p = total.performance}
      <p class="summary">
        <span class="tnum">청산 {p.closed}건</span>{#if p.closed}<span class="dim"> (전략 청산 {p.eligible})</span>{/if} ·
        <span class="tnum">승률 {p.win_rate_bp === null ? '—' : shareText(p.win_rate_bp)}</span> ·
        <span class="tnum" use:tip={p.r_blank_reason}>순 R 평균 {rText(p.r?.mean_bp ?? null) ?? '—'} · 중앙 {rText(p.r?.median_bp ?? null) ?? '—'}</span> ·
        <span class="tnum">PF {ratioText(p.r?.profit_factor_bp ?? null) ?? '—'}</span>
        {#each p.money as mo (mo.currency)} · <span class="tnum dir-{decimalDirection(mo.net)}" use:tip={`수수료·세금 ${moneyText(mo.fees, mo.currency)} 차감 · 수수료 전 ${moneyText(mo.gross_before_fees, mo.currency)}`}>순손익 {moneyText(mo.net, mo.currency)}</span>{/each}
        · <span class="tnum">후보 {total.funnel.candidates} → 체결 {total.funnel.filled}</span>
        <span class="sub">{periodText} · {a.period.basis}</span>
      </p>
    {/if}
    {/if}
  </div>

  {#if error && a === null}
    <ErrorState {error} pending={loading} onretry={load} />
  {:else if a === null}
    <SkLines lines={10} />
  {:else}
    {#if a.blank_reason}<p class="note warn">{a.blank_reason}</p>{/if}
    {#if error}<ErrorState {error} pending={loading} onretry={load} compact />{/if}

    <!-- §16 목표 측정(주 10–30 %) — 시장 하나일 때, 요약 바로 아래(정민님 목표가 맨 위) -->
    {#if scope !== 'ALL'}
      <ContractGap field="R 분포(구간별 청산 수 막대)" reason="ui.runtime_measure.v1 r_stats 는 표본 · 승률 · 평균 R · 손익비 · 기대값만 — 구간 분포 없음(시안 복기 R 분포)" compact />
      <MeasurePanel market={scope} />
      <!-- DESK-1018 C8 셋업 성과판 — 검색식 선정력(무작위 대비)과 계좌별 실체결을 따로 -->
      <SetupPerformanceBoard market={scope} {period} />
    {/if}

    <!-- 피드백 — 서버 판정 문장 -->
    <Section dense id="rv-fb" title="피드백" meta={feedbackMeta(rows.flatMap((g) => g.verdicts))}>
      {#if fired.length}
        <ul class="fb">
          {#each fired as { g, v } (g.key + v.code)}
            <li class="sev-{v.severity}"><button type="button" class="link" onclick={() => (picked = g.key)}>{groupName(g)}</button><span class="ft">{v.text}</span></li>
          {/each}
        </ul>
      {:else}
        <ul class="gates">
          {#each gates as v (v.sample)}
            <li><Term domain="verdict" code={v.code} /><span class="tnum">{v.n}/{v.required}</span></li>
          {/each}
        </ul>
      {/if}
    </Section>

    <!-- 전략·검출기 요약 -->
    <Section dense id="rv-grp" title="전략·검출기별" meta={{ tone: 'muted', text: `${rows.length}개 묶음` }}>
      {#if rows.length === 0}
        <p class="blank">이 기간에 후보·거래·미진입 기록 없음</p>
      {:else}
        <div class="grp">
          <div class="gr head" aria-hidden="true">
            <span>전략 · 진입 경로</span>
            <span class="num">후보 → 셋업 → 트리거 → 체결</span>
            <span class="num">거래</span>
            <span class="num">승률</span>
            <span class="num">순 R 평균 · 중앙</span>
            <span class="num">PF</span>
            <span class="num">순손익</span>
            <span class="num">청산 효율</span>
            <span>판정</span>
          </div>
          {#each rows as g (g.key)}
            {@const p = g.performance}
            <button type="button" class="gr" aria-pressed={selected?.key === g.key} onclick={() => (picked = g.key)}>
              <span class="gn">{groupName(g)}{#if g.path.blank_reason}<span class="why" use:tip={g.path.blank_reason} aria-label={`경로 사유 — ${g.path.blank_reason}`}>i</span>{/if}</span>
              <span class="num tnum" data-k="깔때기">{g.funnel.candidates} → {g.funnel.scenario_ready} → {g.funnel.triggered} → {g.funnel.filled}</span>
              <span class="num tnum" data-k="거래">{p.closed}{#if p.closed !== p.eligible}<span class="dim">({p.eligible})</span>{/if}</span>
              <span class="num tnum" data-k="승률">{p.win_rate_bp === null ? '—' : shareText(p.win_rate_bp)}</span>
              <span class="num tnum" data-k="순 R">{p.r ? `${rText(p.r.mean_bp)} · ${rText(p.r.median_bp)}` : '—'}</span>
              <span class="num tnum" data-k="PF">{ratioText(p.r?.profit_factor_bp ?? null) ?? '—'}</span>
              <span class="num tnum" data-k="순손익">{#each p.money as mo, i (mo.currency)}{#if i} · {/if}<span class="dir-{decimalDirection(mo.net)}">{moneyText(mo.net, mo.currency)}</span>{:else}—{/each}</span>
              <span class="num tnum" data-k="청산 효율">{g.management.capture.median_bp === null ? '—' : shareText(g.management.capture.median_bp)}</span>
              <span class="badges">
                {#each badges(g) as v (v.code)}<span class="badge sev-{v.severity}"><Term domain="verdict" code={v.code} /></span>{/each}
                <span class="badge sample" use:tip={'표본 = R 이 있는 전략 청산 수 / 판정 게이트'}>표본 {g.sample.eligible}/{g.sample.required}</span>
              </span>
            </button>
          {/each}
        </div>
      {/if}
    </Section>

    {#if selected}
      <Section dense id="rv-detail" title={groupName(selected)} meta={selected.market ? { tone: 'muted', text: say('reviewScope', selected.market) } : { tone: 'muted', text: '국장·미장 통합(R·건수만 합산, 금액은 통화별)' }}>
        <AttributionDetail group={selected} trades={tradesOf(a.trades, selected)} />
      </Section>
    {/if}

    <div class="pair">
    <!-- U5 진입 반사실 — 시장 하나일 때(서버 entry_arms) -->
    {#if d && d.entry_arms}
      {@const ea = d.entry_arms}
      {@const warn = ea.totals.some((g) => g.comparisons.some((c) => c.verdict.status === 'FIRED' && c.verdict.severity === 'WARN'))}
      <div class="half"><Section dense id="rv-arms" title="진입 팔 · 즉시 · 현행 · 스타터" meta={{ tone: warn ? 'warn' : 'muted', text: ea.rows ? `후보 ${ea.candidates}` : '기록 없음' }}>
        <EntryArms block={ea} />
      </Section></div>
    {/if}

    <!-- 검증 기록 — 시장 하나일 때(세 갈래 · trial · 세션) -->
    {#if d}
      <div class="half"><Section dense id="rv-rec" title="검증 기록">
        <h3>세 갈래 모의 체결 <span class="dim">— execd 결과 · 대표값 = 현실</span></h3>
        {#if d.shadow_results === null}
          <Absent what="세 갈래 모의 체결" reason={d.shadow_results_blank_reason} short={absentLine} />
        {:else if d.shadow_results.rows.length === 0}
          <p class="blank">세 갈래 결과 없음 — 이 계좌에 execd 가 가격을 매긴 주문이 아직 없음</p>
        {:else}
          <ul class="rows">
            {#each d.shadow_results.rows as s (s.intent_id)}
              <li>
                <span class="nm">{nameOf(s)}</span> <Term domain="side" code={s.side} /> · {stamp(s.simulated_at)}
                {#each s.arms as a3 (a3.arm)}
                  <span class="sub" class:head={a3.headline}><Term domain="arm" code={a3.arm} />{#if a3.headline} · 대표{/if} · 체결 {decimalText(a3.filled_qty)} @ {a3.avg_fill ? decimalText(a3.avg_fill) : '—'} · 수수료 {decimalText(a3.fees)} · 손익 <span class="dir-{decimalDirection(a3.pnl)}" use:tip={'체결 뒤 마지막 표시가 기준 · 수수료 차감 — 실현 손익 아님'}>{decimalText(a3.pnl)}</span> · MFE {decimalText(a3.mfe)} · MAE {decimalText(a3.mae)} · <Term domain="precisionTier" code={a3.precision_tier} /></span>
                {/each}
              </li>
            {/each}
          </ul>
        {/if}

        <h3>등록된 trial <span class="dim">— 봉인된 세션마다 러너가 등록</span></h3>
        {#if d.trials === null}
          <Absent what="등록된 trial" reason={d.blank_reason} short={absentLine} />
        {:else if d.trials.rows.length === 0}
          <p class="blank">등록된 trial 없음 — 봉인된 세션이 아직 없음</p>
        {:else}
          <ul class="rows">
            {#each d.trials.rows as t (t.trial_spec_hash)}
              <li>
                {t.package_version ?? '—'} · 변형 {t.variants_tested ?? '—'} · {stamp(t.recorded_at)}
                {#each t.capsules as c (c.replay_mode)}
                  <span class="sub">재현 캡슐 <Term domain="replayMode" code={c.replay_mode} /> · <Term domain="inputSnapshot" code={c.input_snapshot} /> · <span class="mono" use:tip={c.decision_tape_hash}>{short(c.decision_tape_hash)}</span></span>
                {/each}
              </li>
            {/each}
          </ul>
        {/if}

        <h3>세션 감사 <span class="dim">— 최근 5 세션</span></h3>
        {#if d.sessions === null}
          <Absent what="세션 감사" reason={d.blank_reason} short={absentLine} />
        {:else if d.sessions.rows.length === 0}
          <p class="blank">이 계좌의 결정 기록(세션) 없음</p>
        {:else}
          <ul class="rows">
            {#each d.sessions.rows.slice(0, 5) as s (s.run_id)}
              <li>
                <span class="tnum">{s.session ?? `세션 — ${reasonText(s.blank_reason)}`}</span> · <Term domain="replayMode" code={s.replay_mode} /> · 링크 {s.link_count}{#if s.last_kind} · 마지막 <Term domain="tapeKind" code={s.last_kind} />{/if}
                {#if s.sealed_at && s.books}
                  <span class="sub">봉인 {stamp(s.sealed_at)} · 누적 실현(봉인 시점) <span class="tnum dir-{decimalDirection(s.books.realized_pnl)}">{decimalText(s.books.realized_pnl)}</span> · 원가 기준 {decimalText(s.books.book_at_cost)}</span>
                {:else}
                  <span class="sub">{s.blank_reason ?? '봉인 전'}</span>
                {/if}
              </li>
            {/each}
          </ul>
        {/if}
        <div class="gaps">
          <GapFold gaps={['R1', 'R2', 'R3', 'R4'].flatMap((z) => gapsIn(d.gaps, z))} noun="검증 항목" label={gapLabel} />
        </div>
      </Section></div>
    {/if}
    </div>

    <div class="gaps">
      <GapFold gaps={a.gaps} noun="귀인 항목" label={gapLabel} />
      {#each a.bars.filter((b) => b.status === 'UNREADABLE' || b.status === 'PARTIAL') as b (b.market)}
        <ContractGap field={`${say('reviewScope', b.market)} 일봉`} reason={b.blank_reason ?? `완료 일봉 ${b.with_bars}/${b.instruments} 종목 — 없는 종목은 경로·검출기 값 없음`} compact />
      {/each}
    </div>

    {#if a.row_defects.length || (d?.row_defects.length ?? 0)}
      <details class="defects">
        <summary>러너 DB 에서 읽지 못한 행 {a.row_defects.length + (d?.row_defects.length ?? 0)}건 제외</summary>
        <ul>{#each [...a.row_defects, ...(d?.row_defects ?? [])] as x, i (i)}<li class="mono">{x.table} · {x.key} — {x.reason}</li>{/each}</ul>
      </details>
    {/if}
    <RowDefects defects={[...a.defects, ...(d?.defects ?? [])]} />
    <p class="foot">원천 러너 기록 · 요청 때 읽음(계좌 스냅샷이 바뀌면 다시 읽음) · {attr ? stamp(attr.generated_at) : '—'}</p>
  {/if}
</div>

<style>
  .rv {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 18px;
    min-width: 0;
  }

  .controls {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 20px;
    padding-bottom: 10px;
    border-bottom: 1px solid var(--line);
  }

  .summary {
    flex: 1 1 420px;
    min-width: 0;
    font-size: var(--fs-13);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .summary .tnum {
    font-family: var(--f-mono);
    font-weight: 600;
  }

  .summary .sub {
    display: block;
    margin-top: 2px;
    font-weight: 400;
  }

  .pair {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 18px 28px;
  }

  .pair > :only-child {
    grid-column: 1 / -1;
  }

  @media (max-width: 1100px) {
    .pair {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  .half {
    min-width: 0;
  }

  .note.warn {
    font-size: var(--fs-14);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  h3 {
    margin: 18px 0 8px;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink2);
  }

  h3:first-child {
    margin-top: 0;
  }

  h3 .dim {
    font-weight: 400;
  }

  .blank,
  .dim,
  .foot {
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .sub {
    display: block;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .sub.head {
    color: var(--ink2);
  }

  .fb,
  .gates,
  .rows {
    display: grid;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .fb li {
    display: grid;
    grid-template-columns: minmax(10em, 16em) minmax(0, 1fr);
    gap: 4px 12px;
  }

  .fb li.sev-WARN .ft {
    color: var(--ink);
  }

  .gates {
    grid-template-columns: repeat(auto-fill, minmax(14em, 1fr));
    gap: 4px 16px;
    color: var(--ink3);
  }

  .gates li {
    display: flex;
    justify-content: space-between;
    gap: 8px;
  }

  .grp {
    display: grid;
    font-size: var(--fs-13);
  }

  .gr {
    display: grid;
    grid-template-columns: minmax(0, 1.8fr) 11em 3.5em 5em 9em 3.5em minmax(0, 1.3fr) 5em minmax(0, 1.4fr);
    gap: 4px 10px;
    align-items: baseline;
    width: 100%;
    padding: 6px 6px;
    margin: 0;
    background: none;
    border: 0;
    border-top: 1px solid var(--line);
    color: var(--ink);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .gr.head {
    padding-top: 0;
    border-top: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
    cursor: default;
  }

  button.gr:hover {
    background: var(--s2);
  }

  button.gr[aria-pressed='true'] {
    background: var(--s3);
  }

  .gn {
    font-weight: 500;
    overflow-wrap: anywhere;
  }

  .why {
    display: inline-grid;
    place-items: center;
    width: 14px;
    height: 14px;
    margin-left: 6px;
    border: 1px solid var(--line2);
    border-radius: 50%;
    font-size: 10px;
    font-weight: 500;
    font-style: italic;
    color: var(--ink3);
    vertical-align: 1px;
  }

  .num {
    text-align: right;
  }

  .badges {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .badge {
    font-size: var(--fs-12);
    padding: 1px 6px;
    border: 1px solid var(--line2);
    border-radius: 999px;
    color: var(--ink2);
  }

  .badge.sev-WARN {
    color: var(--ink);
    font-weight: 600;
    border-color: var(--warn);
  }

  .badge.sample {
    color: var(--ink3);
  }

  .nm {
    font-weight: 500;
  }

  .link {
    padding: 0;
    background: none;
    border: 0;
    color: var(--ink);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .link:hover {
    text-decoration: underline;
  }

  .gaps {
    display: grid;
    gap: 2px;
    margin-top: 14px;
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  .defects {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  @media (max-width: 1100px) {
    .gr.head {
      display: none;
    }

    /* 좁은 화면 — 한 묶음 = 이름 한 줄 + 이름표 붙은 수치 칸들(줄바꿈, 가로 넘침 없음). */
    .gr {
      grid-template-columns: repeat(auto-fill, minmax(9.5em, 1fr));
    }

    .gr .gn,
    .gr .badges {
      grid-column: 1 / -1;
    }

    .gr > span[data-k] {
      text-align: left;
      font-size: var(--fs-12);
      color: var(--ink2);
    }

    .gr > span[data-k]::before {
      content: attr(data-k) ' ';
      color: var(--ink3);
    }

    .fb li {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>
