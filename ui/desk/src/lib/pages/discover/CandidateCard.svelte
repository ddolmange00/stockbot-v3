<script lang="ts">
  /**
   * 시장 후보 정보 카드(§17.1, 2026-09-27 대표님 "종목을 누르면 카드 안에 그 종목이 뜬 이유 · 자세한 시나리오").
   * 순서: (a) 왜 후보에 올랐나 → (b) 시나리오 상세 → (c) 핵심 레벨 → (d) 일봉 차트 → (e) 최근 이벤트 → (f) 이동 단추.
   *
   * 원천 세 개를 한 번씩 요청한다(고른 종목 하나만 — 목록 행마다 받지 않는다 · §11):
   * - `ui.candidate_detail.v1` — 스캔 파일의 그 행 근거(발화 신호·검색식 탈락·점수 축·등급 근거·플레이북별 레벨·시나리오 정합).
   * - `ui.scenario_request.v1` — 러너 S04 규칙을 lake 완료 일봉으로 지금 계산한 시나리오(분석용 — 봇 후보·주문 없음).
   * - `ui.symbol_quick.v1` — 60일 일봉 · 최근 이벤트 3.
   * 화면은 값을 만들지 않는다: 강조 레벨은 서버 `levels.emphasis`(진입 대기 라벨이 기다리는 레벨), 성립·불성립은 서버 `verdict`,
   * 레벨 정렬·겹 그림은 표현만. 모르는 코드는 사전(glossary)에 없으면 원문 + "번역 없음".
   */
  import type { ScanRow } from '../../data/discover';
  import type { CandidateDetail, MatchDetail, ScenarioRequest } from '../../data/candidateDetail';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { analysisPath } from '../../nav';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Mark from '../../widgets/state/Mark.svelte';
  import Term from '../../widgets/Term.svelte';
  import CandleChart, { type Level } from '../analysis/CandleChart.svelte';
  import { InstrumentQuery } from '../analysis/query.svelte';
  import { DetailQuery } from './detail.svelte';
  import { COMPARE_MAX, gradeScoreText, pctText, priceText, rowKey, scoreText, signTone } from './view';

  let {
    row,
    compare,
    oncompare,
    onclose = null,
  }: {
    row: ScanRow;
    compare: readonly string[];
    oncompare: (row: ScanRow) => void;
    /** 폰·좁은 화면의 전체 화면 시트일 때 닫기. */
    onclose?: (() => void) | null;
  } = $props();

  const market = $derived(row.market);
  const symbol = $derived(row.symbol ?? '');

  const cq = new DetailQuery<{ kind: 'candidate'; market: 'KR' | 'US'; symbol: string }>();
  const sq = new DetailQuery<{ kind: 'scenario'; market: 'KR' | 'US'; symbol: string }>();
  const qq = new InstrumentQuery<{ kind: 'quick'; market: 'KR' | 'US'; symbol: string }>();
  const creq = $derived({ kind: 'candidate' as const, market, symbol });
  const sreq = $derived({ kind: 'scenario' as const, market, symbol });
  const qreq = $derived({ kind: 'quick' as const, market, symbol });
  $effect(() => cq.set(symbol ? creq : null));
  $effect(() => sq.set(symbol ? sreq : null));
  $effect(() => qq.set(symbol ? qreq : null));

  const d = $derived<CandidateDetail | null>(cq.state.env?.data ?? null);
  const s = $derived<ScenarioRequest | null>(sq.state.env?.data ?? null);
  const quick = $derived(qq.state.env?.data ?? null);

  // 일봉 색인이 데워지는 중이면 잠시 뒤 다시 묻는다(20번까지 — §19 P-01 과 같은 규칙).
  let retries = 0;
  $effect(() => {
    void symbol;
    retries = 0;
  });
  $effect(() => {
    if (!quick || quick.mini.completeness === 'COMPLETE' || retries >= 20) return;
    const timer = setTimeout(() => {
      retries += 1;
      qq.reload(qreq);
    }, 1500);
    return () => clearTimeout(timer);
  });

  const num = (v: string | null | undefined): number | null => (v === null || v === undefined ? null : Number(v));
  const px = (v: number | null) => priceText(v, market);
  const pxs = (v: string | null | undefined) => priceText(num(v), market);
  const bpPct = (bp: number | null) => (bp === null ? '—' : `${(bp / 100).toFixed(2)}%`);
  const nf1 = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 1 });
  const nf0 = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 0 });

  const picked = $derived(compare.includes(rowKey(row)));

  // ── (c) 핵심 레벨: 서버 강조 + 스캔 key_levels 를 가격 순 사다리로(표현만) ──
  const RESIST = new Set(['resistance', 'weekly_resistance', 'resistance_zone_lo', 'resistance_zone_hi', 'supply_zone_lo', 'supply_zone_hi', 'ma_resistance', 'fib_resistance', 'trendline_resistance', 'prior_high', 'vp_vah', 'limit_up_price', 'pattern_target']);
  const SUPPORT = new Set(['support', 'weekly_support', 'support_zone_lo', 'support_zone_hi', 'ma_support', 'fib_support', 'trendline_support', 'prior_low', 'vp_val', 'intraday_swing_low']);
  const NOT_PRICE = new Set(['support_zone_count', 'resistance_zone_count', 'supply_zone_strength', 'catalyst_age_sec']);

  interface Rung {
    key: string;
    price: number;
    family: 'RESISTANCE' | 'SUPPORT' | 'NEUTRAL';
  }

  const rungs = $derived.by<Rung[]>(() => {
    const key = d?.levels?.key;
    if (!key) return [];
    return Object.entries(key)
      .filter(([k]) => !NOT_PRICE.has(k))
      .map(([k, v]) => ({ key: k, price: v, family: RESIST.has(k) ? ('RESISTANCE' as const) : SUPPORT.has(k) ? ('SUPPORT' as const) : ('NEUTRAL' as const) }))
      .sort((a, b) => b.price - a.price);
  });

  const emphasis = $derived(d?.levels?.emphasis ?? null);
  const reference = $derived(d?.why?.capture.price ?? row.reference_price.value);

  function roleWord(role: 'RESISTANCE' | 'SUPPORT' | null): string {
    return role === 'RESISTANCE' ? '돌파 기준(저항)' : role === 'SUPPORT' ? '지지' : '레벨';
  }

  // ── (d) 차트 레벨: 강조 레벨 + (S04 시나리오 성립 시) 트리거·손절, 아니면 스캔 때 정합된 플레이북의 진입·손절 ──
  const supported = $derived<MatchDetail | null>(d?.scenario_match?.outcomes.find((o) => o.status === 'SUPPORTED') ?? null);
  const chartLevels = $derived.by<Level[]>(() => {
    const out: Level[] = [];
    if (emphasis?.price !== null && emphasis?.price !== undefined) out.push({ key: 'emphasis', price: String(emphasis.price), label: roleWord(emphasis.role), tone: 'target' });
    if (s?.scenario) {
      out.push({ key: 's04-entry', price: s.scenario.entry, label: 'S04 트리거', tone: 'entry' });
      if (s.scenario.stop) out.push({ key: 's04-stop', price: s.scenario.stop, label: 'S04 손절', tone: 'stop' });
    } else if (supported) {
      if (supported.entry !== null) out.push({ key: 'm-entry', price: String(supported.entry), label: `${say('strategy', supported.playbook)} 진입`, tone: 'entry' });
      if (supported.stop !== null) out.push({ key: 'm-stop', price: String(supported.stop), label: '손절', tone: 'stop' });
    }
    return out;
  });

  function detFact(facts: Readonly<Record<string, string | number | boolean | null>> | null, key: string): string {
    const v = facts?.[key];
    if (v === null || v === undefined) return '—';
    if (typeof v === 'number') return nf1.format(v);
    return String(v);
  }
</script>

<article class="card" aria-label="{row.name ?? symbol} 정보 카드">
  <header class="hd">
    <div class="ttl">
      <h2>{row.name ?? d?.name ?? symbol} <span class="code mono">{symbol}</span></h2>
      <p class="line tnum">
        <span class="grade"><b>{row.grade?.grade ?? '—'}</b> {gradeScoreText(row).split(' ')[1]}</span>
        <span>기준가 {px(row.reference_price.value)}</span>
        <span>현재가 {px(row.current_price)}{#if row.current_price_stale === true}<Mark reason="현재가 낡음 — 마지막 시세 시각 이후 갱신 없음" />{/if}</span>
        <span class="tone-{signTone(row.change?.pct)}">{pctText(row.change?.pct)}</span>
      </p>
    </div>
    {#if onclose}<button type="button" class="close" onclick={onclose} aria-label="정보 카드 닫기">닫기</button>{/if}
  </header>

  <!-- (a) 왜 후보에 올랐나 -->
  <section class="sec" aria-labelledby="why-{symbol}">
    <h3 id="why-{symbol}"><span class="eb">A</span>왜 후보에 올랐나</h3>
    {#if d && d.why}
      {@const w = d.why}
      <p class="lead">
        <Term domain="strategy" code={w.scan_strategy ?? w.candidate_types[0] ?? null} empty="스캔 전략 없음" /> 스캔{#if w.entry_strategy}{' → '}<b><Term domain="strategy" code={w.entry_strategy} /></b>{/if}
        {#if w.thesis_type}<span class="dim">{' · '}<Term domain="thesisType" code={w.thesis_type} />{#if w.expected_path}{' · '}기대 경로 <Term domain="expectedPath" code={w.expected_path} />{/if}</span>{/if}
      </p>
      <dl class="kv">
        <dt>후보 유형</dt>
        <dd>{#each w.candidate_types as t, i (t)}{i > 0 ? ' · ' : ''}<Term domain="strategy" code={t} />{/each}{#if w.candidate_types.length === 0}<span class="dim">없음</span>{/if}</dd>
        <dt>편입 경로</dt>
        <dd><Term domain="origin" code={w.origin} empty="모름" />{#if w.rank !== null}<span class="dim">{' · '}선정 순위 {w.rank}{w.display_rank !== null ? ` → 표시 ${w.display_rank}` : ''}</span>{/if}</dd>
        {#if w.allowed_playbooks.length}
          <dt>허용 플레이북</dt>
          <dd>{#each w.allowed_playbooks as p, i (p)}{i > 0 ? ' · ' : ''}<Term domain="strategy" code={p} />{/each}</dd>
        {/if}
        <dt>접근</dt>
        <dd class="tnum">
          상대 거래량 {w.approach.rvol === null ? '—' : `${nf1.format(w.approach.rvol)}배`}
          · 가까운 레벨까지 {w.approach.nearest_level_dist_atr === null ? '—' : `${nf1.format(w.approach.nearest_level_dist_atr)} ATR`}
          {#if w.capture.atr !== null}<span class="dim">{' · '}ATR {px(w.capture.atr)}</span>{/if}
        </dd>
        {#if w.supply}
          <dt>수급</dt>
          <dd class="tnum">외국인 {w.supply.foreign_net_buy === null ? '—' : nf0.format(w.supply.foreign_net_buy)} · 기관 {w.supply.institution_net_buy === null ? '—' : nf0.format(w.supply.institution_net_buy)} <span class="dim">({w.supply.data_date ?? '날짜 없음'} 순매수)</span></dd>
        {/if}
      </dl>

      {#if w.signals.detected.length || w.signals.engines.length}
        <h4>통과 근거 — 발화한 신호</h4>
        <p class="chips">
          {#each w.signals.detected as code (code)}<span class="chip"><Term domain="signal" code={code} /></span>{/each}
        </p>
        {#if w.signals.engines.length}
          <ul class="engines tnum">
            {#each w.signals.engines as e, i (i)}
              <li><Term domain="usEngine" code={e.engine} /> <span class="dim">(<Term domain="engineFamily" code={e.family} />)</span> 백분위 {e.pctile === null ? '—' : nf1.format(e.pctile)}</li>
            {/each}
          </ul>
        {/if}
        <p class="dim small">
          평가했으나 발화하지 않은 탐지기 {w.signals.evaluated_false_count}개{#if w.signals.not_evaluated.length}{' · '}이력 부족으로 평가 못 함 {w.signals.not_evaluated.length}개{/if}
        </p>
      {/if}
      {#if w.signals.screener_misses.length}
        <details class="fold">
          <summary>검색식 {w.signals.screener_misses.length}개는 탈락 — 어디서 떨어졌나</summary>
          <ul class="misses">
            {#each w.signals.screener_misses as m (m.screener + m.gate)}
              <li><Term domain="strategy" code={m.screener} /> <span class="dim">—</span> <Term domain="gate" code={m.gate} /> 에서 탈락</li>
            {/each}
          </ul>
        </details>
      {/if}

      <h4>점수 3축</h4>
      <ul class="scores tnum">
        {#each [['context', w.scores.context], ['swing', w.scores.swing], ['intraday', w.scores.intraday]] as [k, v] (k)}
          <li>
            <span class="sk">{k === 'context' ? '종합' : k === 'swing' ? '스윙' : '장중'}</span>
            <b class="sv">{scoreText(v as number | null)}</b>
            <span class="dim small">{say('scoreMeaning', k as string)}</span>
          </li>
        {/each}
      </ul>

      {#if w.playbook_score}
        {@const b = w.playbook_score}
        <h4><Term domain="strategy" code={b.playbook} /> 플레이북 점수 <span class="tnum">{b.score === null ? '—' : nf1.format(b.score)}</span></h4>
        <ul class="axes tnum">
          {#each b.axes as a, i (i)}
            <li class:absent={a.score === null}>
              <span><Term domain="scoreAxis" code={a.axis} /></span>
              {#if a.score === null}<span class="dim"><Term domain="scoreState" code={a.state} /></span>{:else}<span class="bar" style:--w="{Math.max(0, Math.min(100, a.score))}%"></span><span>{nf1.format(a.score)}</span>{/if}
            </li>
          {/each}
        </ul>
      {/if}

      {#if w.grade}
        {@const g = w.grade}
        <h4>등급 {g.grade ?? '—'} — 5축 중 {g.axes_hit.length}축 적중 <span class="dim small">(A ≥ 3 · B ≥ 2)</span></h4>
        <ul class="grade-axes">
          {#each g.axes_hit as a (a)}<li><span class="ok">적중</span> <Term domain="axis" code={a} /> <span class="dim small">— {say('gradeAxisRule', a)}</span></li>{/each}
          {#each g.axes_missing as a (a)}<li><span class="miss">못 잼</span> <Term domain="axis" code={a} /> <span class="dim small">— {say('gradeAxisRule', a)}</span></li>{/each}
        </ul>
        <p class="dim small">
          등급 근거: <Term domain="basis" code={g.basis} />{#if g.measurement}{' · '}검증 계약 {g.measurement.horizon_days ?? '—'}일 뒤 순위 상관, 월 {g.measurement.min_observations ?? '—'}회 이상 관측 뒤 판정{/if}
          · 등급은 랭킹·사이징·진입에 쓰지 않음(가중 0)
        </p>
      {/if}
    {:else if d && !d.found}
      <p class="blank">{d.blank_reason ?? '스캔 근거 없음'}</p>
    {:else if cq.state.error}
      <ErrorState error={cq.state.error} pending={cq.state.pending} onretry={() => cq.reload(creq)} compact />
    {:else}
      <SkLines lines={6} />
    {/if}
  </section>

  <!-- (b) 시나리오 상세 -->
  <section class="sec" aria-labelledby="sc-{symbol}">
    <h3 id="sc-{symbol}"><span class="eb">B</span>시나리오</h3>

    {#if d?.scenario_match}
      {@const m = d.scenario_match}
      <h4>스캔 때 정합 <span class="dim small">(플레이북별 진입·손절 — {d.scan?.trading_date ?? '거래일 모름'} 스캔{#if d.scan?.expired}{' · '}유효기간 지남{/if})</span></h4>
      <ul class="outcomes">
        {#each m.outcomes as o, i (i)}
          <li class:supported={o.status === 'SUPPORTED'}>
            <p class="oh">
              <b><Term domain="strategy" code={o.playbook} /></b>
              <span class="st st-{o.status}"><Term domain="matchStatus" code={o.status} /></span>
              {#if o.rejection_reason}<span class="dim">— <Term domain="rejection" code={o.rejection_reason} /></span>{/if}
            </p>
            {#if o.status === 'SUPPORTED'}
              <p class="tnum">
                진입 <b>{px(o.entry)}</b> · 손절 <b>{px(o.stop)}</b>{#if o.stop_floor_source}<span class="dim"> (<Term domain="floorSource" code={o.stop_floor_source} />)</span>{/if}
                · 목표 {o.target === null ? '없음(추적 청산)' : px(o.target)}
                {#if o.basis}<span class="dim">{' · '}기준 <Term domain="matchBasis" code={o.basis} /></span>{/if}
              </p>
            {/if}
            <p class="small">
              {#if o.confirmation.length}확인 {#each o.confirmation as c, j (c)}{j > 0 ? ' · ' : ''}<Term domain="predicate" code={c} />{/each}{/if}
              {#if o.invalidation.length}<span class="dim">{' · '}무효 {#each o.invalidation as c, j (c)}{j > 0 ? ' · ' : ''}<Term domain="predicate" code={c} />{/each}</span>{/if}
              {#if o.valid_until}<span class="dim">{' · '}유효 ~{kstStamp(o.valid_until, now.minute)}</span>{/if}
            </p>
          </li>
        {/each}
        {#if m.outcomes.length === 0}<li class="dim">정합 결과 없음{#if m.gap_reason} — <Term domain="rejection" code={m.gap_reason} />{/if}</li>{/if}
      </ul>
    {:else if d && d.found}
      {#each d.gaps as g (g.field)}<p class="dim small">{g.reason}</p>{/each}
    {/if}

    <h4>S04 엔진 — 지금 완료 일봉 기준 <span class="dim small" use:tip={s?.read_only.note ?? '분석용 계산 — 봇 후보·주문 없음'}>분석용</span></h4>
    {#if s}
      <p class="verdict v-{s.status}">
        <b><Term domain="scenarioVerdict" code={s.verdict.code} /></b>
        {#if s.status !== 'SCENARIO' && s.verdict.reason}<span class="dim">{' — '}{s.verdict.reason}</span>{/if}
      </p>
      {#if s.runner.tracked === false}<p class="dim small">{s.runner.tracked_blank_reason}</p>{/if}
      {#if s.detection}
        <p class="small tnum">검출 <Term domain="detector" code={s.detection.detector} /> · 레벨 {pxs(s.detection.breakout_level)} · {s.detection.detected_date ?? '—'}{s.detection.age_trading_days !== null ? ` (${s.detection.age_trading_days}거래일 전)` : ''}</p>
      {/if}
      {#if s.scenario}
        {@const sc = s.scenario}
        <dl class="kv tnum">
          <dt>유형</dt>
          <dd>돌파 트리거 · <Term domain="scenarioState" code={sc.state} /></dd>
          <dt>트리거</dt>
          <dd><b>{pxs(sc.entry)}</b> <span class="dim">(마지막 종가 대비 {bpPct(sc.entry_distance_bp)})</span></dd>
          <dt>손절(무효화)</dt>
          <dd><b>{pxs(sc.stop)}</b> <span class="dim">· 바닥 {pxs(sc.floor)} <Term domain="floorSource" code={sc.floor_source} />{sc.atr_floor_widened ? ' · 1 ATR 로 넓힘' : ''} · 손절 폭 {bpPct(sc.stop_width_bp)}</span></dd>
          <dt>목표·청산</dt>
          <dd>
            목표가 없음 — 추적 청산{#if sc.take_profit.tp1}{' · '}1차 {pxs(sc.take_profit.tp1)}{/if}{#if sc.take_profit.tp2}{' · '}2차 {pxs(sc.take_profit.tp2)}{/if}
            {#if s.exits && s.exits.grammar === 'SWING'}
              <span class="dim small"
                >({s.exits.tp1_r}R 에서 {Math.round(Number(s.exits.tp1_fraction) * 100)}% · {s.exits.tp2_r}R 에서 {Math.round(Number(s.exits.tp2_fraction) * 100)}% · {s.exits.trail_r}R 뒤 샹들리에 {s.exits.chandelier_atr} ATR 추적 · {s.exits.time_stop_stall_bars}봉 정체 시간 손절 · 최대 {s.exits.holding_limit_trading_days}거래일)</span
              >
            {/if}
          </dd>
          <dt>사이징</dt>
          <dd>
            1R = 자본의 {s.sizing ? Number(s.sizing.risk_budget_bp) / 100 : '—'}% · 주당 위험 {pxs(sc.risk_per_share)}
            <span class="dim small">· 추격 상한 {s.sizing ? Number(s.sizing.chase_cap_bp) / 100 : '—'}% · 손절 폭 {s.sizing ? Number(s.sizing.max_stop_width_bp) / 100 : '—'}% 넘으면 거부 · 수량은 발주 직전 계좌 기준</span>
          </dd>
          <dt>유효기간</dt>
          <dd>{sc.expiry_at ? kstStamp(sc.expiry_at, now.minute) : '—'} <span class="dim small">(검출일 장 마감 + 5거래일)</span></dd>
        </dl>
      {/if}
      {#if s.gates.length}
        <ul class="gates small tnum">
          {#each s.gates as g (g.gate)}
            <li><span class={g.passed === false ? 'miss' : 'ok'}>{g.passed === false ? '미달' : g.passed ? '통과' : '모름'}</span> <Term domain="scenarioGate" code={g.gate} /> <span class="dim">— {g.rule}{g.measured_bp !== null ? ` · 측정 ${bpPct(g.measured_bp)}` : ''}</span></li>
          {/each}
        </ul>
      {/if}
      {#if !s.scenario && s.detectors.length}
        <ul class="detectors small">
          {#each s.detectors as det (det.detector)}
            <li>
              <b><Term domain="detector" code={det.detector} /></b>
              {#if !det.evaluated}<span class="dim">{' — '}{det.blank_reason}</span>
              {:else if det.fired}<span class="ok">{' 발화'}</span>
              {:else}
                <span class="dim">{' — '}미달:{' '}</span>{#each det.reasons as r, j (r)}{j > 0 ? ' · ' : ''}<Term domain="detectorReason" code={r} />{/each}
                {#if det.detector === 'MOMENTUM_52W'}<span class="dim tnum"> (종가 {pxs(String(det.facts?.close ?? ''))} / 52주 고가 {pxs(String(det.facts?.high_52w ?? ''))} · 거래량 {detFact(det.facts, 'vrat')}배)</span>{/if}
                {#if det.detector === 'RECTANGLE' && det.facts}<span class="dim"> (<Term domain="rectState" code={String(det.facts.state)} />)</span>{/if}
              {/if}
            </li>
          {/each}
        </ul>
      {/if}
      {#if s.entry_rules}
        <h4>다음 확인 사항 <span class="dim small">(러너가 {s.entry_rules.trigger_tf === 'M15' ? '15분봉' : s.entry_rules.trigger_tf} 마감마다 판정)</span></h4>
        <ul class="rules small">
          <li><Term domain="guardExpr" code={s.entry_rules.can_arm} /></li>
          <li><Term domain="guardExpr" code={s.entry_rules.can_trigger} /></li>
          <li class="dim">
            무효 조건 {#each s.entry_rules.invalidation as c, j (c.spec)}{j > 0 ? ' · ' : ''}<Term domain="predicate" code={c.spec} />{/each}
            · 진입 가능 Family {#each s.entry_rules.eligible_families as f, j (f)}{j > 0 ? ' · ' : ''}<Term domain="family" code={f} />{/each}
          </li>
        </ul>
      {/if}
      {#if s.basis}
        <p class="dim small tnum">
          일봉 {s.basis.d1_count ?? '—'}개 · 마지막 거래일 {s.basis.last_trade_date ?? '—'} · 종가 {pxs(s.basis.last_close)}
          <span use:tip={s.gaps.map((g) => g.reason).join('\n') || null}> · 러너와 다른 점 {s.gaps.length}가지</span>
        </p>
      {/if}
    {:else if sq.state.error}
      <ErrorState error={sq.state.error} pending={sq.state.pending} onretry={() => sq.reload(sreq)} compact />
    {:else}
      <SkLines lines={4} />
    {/if}
  </section>

  <!-- (c) 핵심 레벨 — 시나리오 유형(진입 대기 라벨)에 맞는 레벨을 강조 -->
  <section class="sec" aria-labelledby="lv-{symbol}">
    <h3 id="lv-{symbol}"><span class="eb">C</span>핵심 레벨</h3>
    {#if emphasis}
      {#if emphasis.price !== null}
        <p class="emph tnum">
          <Term domain="strategy" code={emphasis.entry_strategy} /> → <b>{roleWord(emphasis.role)} {px(emphasis.price)}</b>
          <span class="dim">
            (<Term domain="strategy" code={emphasis.playbook} /> {emphasis.basis === 'PLAYBOOK_LEVELS' ? '플레이북 레벨' : '종합 레벨'}{#if emphasis.distance_from_reference_pct !== null}{' · '}기준가 대비 {pctText(emphasis.distance_from_reference_pct)}{emphasis.role === 'RESISTANCE' && emphasis.distance_from_reference_pct < 0 ? ' — 이미 위' : ''}{/if})
          </span>
        </p>
      {:else}
        <p class="dim small">{emphasis.blank_reason}</p>
      {/if}
    {/if}
    {#if rungs.length}
      <ol class="ladder tnum">
        {#each rungs as r, i (r.key)}
          {@const above = reference !== null && r.price >= reference}
          {@const prevAbove = i > 0 && reference !== null && rungs[i - 1].price >= reference}
          {#if reference !== null && !above && (i === 0 || prevAbove)}
            <li class="ref"><span>기준가</span><span>{px(reference)}</span></li>
          {/if}
          <li class:focus={emphasis?.role !== null && emphasis?.role !== undefined && r.family === emphasis.role} class:hot={emphasis?.price === r.price && r.family === emphasis?.role}>
            <span><Term domain="levelSource" code={r.key} /></span>
            <span>{px(r.price)}</span>
          </li>
        {/each}
        {#if reference !== null && rungs.every((r) => r.price >= reference)}
          <li class="ref"><span>기준가</span><span>{px(reference)}</span></li>
        {/if}
      </ol>
    {:else if d && d.found}
      <p class="dim small">스캔이 레벨을 남기지 않음</p>
    {/if}
  </section>

  <!-- (d) 일봉 차트 -->
  <section class="sec" aria-labelledby="ch-{symbol}">
    <h3 id="ch-{symbol}"><span class="eb">D</span>일봉</h3>
    {#if quick}
      {#if quick.mini.bars && quick.mini.bars.length}
        <CandleChart bars={quick.mini.bars} levels={chartLevels} height={180} interactive={false} initialSpan={60} label="{symbol} 최근 일봉 {quick.mini.bars.length}개" />
        <p class="dim small tnum">일봉 {quick.mini.bars.length}개 · 마지막 거래일 {quick.mini.last_trade_date ?? '—'}</p>
      {:else}
        <p class="dim small">{quick.mini.bars_blank_reason ?? '일봉 없음'}</p>
      {/if}
    {:else if qq.state.error}
      <ErrorState error={qq.state.error} pending={qq.state.pending} onretry={() => qq.reload(qreq)} compact />
    {:else}
      <SkLines lines={3} />
    {/if}
  </section>

  <!-- (e) 최근 이벤트·공시 -->
  <section class="sec" aria-labelledby="ev-{symbol}">
    <h3 id="ev-{symbol}"><span class="eb">E</span>최근 이벤트·공시</h3>
    {#if quick}
      {#if quick.recent_events.length}
        <ul class="events">
          {#each quick.recent_events.slice(0, 3) as e (e.id)}
            <li><span class="dim tnum">{e.date ?? (e.at ? kstStamp(e.at, now.minute) : '—')}</span> <span class="ty">{e.type === 'DISCLOSURE' ? '공시' : e.type === 'NEWS' ? '뉴스' : e.type}</span> {e.title ?? '제목 없음'}</li>
          {/each}
        </ul>
      {:else}
        <p class="dim small">{quick.analysis_blank_reason ?? '최근 이벤트 없음'}</p>
      {/if}
    {/if}
  </section>

  <!-- (f) 이동 -->
  <footer class="acts">
    <a class="btn primary" href={router.href(analysisPath(market, symbol))}>종목분석 열기</a>
    <button type="button" class="btn" aria-pressed={picked} disabled={!picked && compare.length >= COMPARE_MAX} onclick={() => oncompare(row)}>
      {picked ? '비교에서 빼기' : `비교에 담기 (${compare.length}/${COMPARE_MAX})`}
    </button>
  </footer>
</article>

<style>
  .card {
    display: grid;
    gap: 0;
    min-width: 0;
    font-size: var(--fs-14);
  }

  .hd {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding-bottom: 12px;
  }

  .ttl {
    display: grid;
    gap: 6px;
    min-width: 0;
  }

  h2 {
    margin: 0;
    font-size: var(--fs-20);
    font-weight: 600;
    overflow-wrap: anywhere;
  }

  .code {
    font-size: var(--fs-13);
    color: var(--ink3);
    font-weight: 400;
  }

  .line {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 16px;
    margin: 0;
    color: var(--ink2);
  }

  .grade b {
    font: 600 var(--fs-16) / 1 var(--f-mono);
    color: var(--ink);
    margin-right: 2px;
  }

  .close {
    flex: none;
    font-size: var(--fs-13);
    color: var(--ink);
    background: var(--s2);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    padding: 6px 12px;
    cursor: pointer;
  }

  .sec {
    display: grid;
    gap: 8px;
    padding: 14px 0 16px;
    border-top: 1px solid var(--line);
    min-width: 0;
  }

  h3 {
    display: flex;
    align-items: baseline;
    gap: 8px;
    margin: 0;
    font-size: var(--fs-15);
    font-weight: 600;
  }

  .eb {
    font: 500 var(--fs-12) / 1 var(--f-mono);
    color: var(--ink3);
    letter-spacing: 0.08em;
  }

  h4 {
    margin: 6px 0 0;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  p {
    margin: 0;
    overflow-wrap: anywhere;
    line-height: 1.5;
  }

  .lead {
    font-size: var(--fs-15);
  }

  .dim {
    color: var(--ink3);
  }

  .small {
    font-size: var(--fs-12);
  }

  .blank {
    color: var(--ink3);
  }

  .kv {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    gap: 4px 14px;
    margin: 0;
  }

  .kv dt {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .kv dd {
    margin: 0;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 6px;
  }

  .chip {
    font-size: var(--fs-12);
    color: var(--ink2);
    border: 1px solid var(--line2);
    border-radius: 999px;
    padding: 1px 8px;
  }

  ul,
  ol {
    margin: 0;
    padding: 0;
    list-style: none;
    display: grid;
    gap: 4px;
  }

  .fold summary {
    cursor: pointer;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .misses {
    margin-top: 6px;
    font-size: var(--fs-13);
  }

  .scores li {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 10px;
  }

  .sk {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .scores li > .dim {
    flex: 1 1 100%;
    min-width: 0;
  }

  .sv {
    font-weight: 600;
    min-width: 3.2em;
  }

  .axes li {
    display: grid;
    grid-template-columns: minmax(7em, 10em) minmax(0, 1fr) 3.2em;
    gap: 8px;
    align-items: center;
    font-size: var(--fs-13);
  }

  .axes li > span:last-child {
    text-align: right;
  }

  .axes li.absent {
    grid-template-columns: minmax(7em, 10em) minmax(0, 1fr);
  }

  .bar {
    height: 4px;
    background: linear-gradient(to right, var(--ink2) var(--w), var(--line) var(--w));
    border-radius: 2px;
  }

  .ok {
    color: var(--ink);
    font-size: var(--fs-12);
  }

  .miss {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .grade-axes li {
    font-size: var(--fs-13);
  }

  .outcomes {
    gap: 10px;
  }

  .outcomes li {
    display: grid;
    gap: 2px;
    padding-left: 10px;
    border-left: 2px solid var(--line);
  }

  .outcomes li.supported {
    border-left-color: var(--ink2);
  }

  .oh {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 8px;
    align-items: baseline;
  }

  .st {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .st-SUPPORTED {
    color: var(--ink);
  }

  .verdict {
    font-size: var(--fs-14);
  }

  .v-SCENARIO b {
    color: var(--ink);
  }

  .gates,
  .detectors,
  .rules {
    font-size: var(--fs-13);
  }

  .emph {
    font-size: var(--fs-15);
  }

  .ladder {
    gap: 0;
    font-size: var(--fs-13);
  }

  .ladder li {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 3px 0;
    color: var(--ink3);
    border-bottom: 1px dashed var(--line);
  }

  .ladder li.focus {
    color: var(--ink2);
  }

  .ladder li.hot {
    color: var(--ink);
    font-weight: 600;
  }

  .ladder li.ref {
    color: var(--accent);
    border-bottom-style: solid;
  }

  .events li {
    font-size: var(--fs-13);
    overflow-wrap: anywhere;
  }

  .ty {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .acts {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    padding-top: 14px;
    border-top: 1px solid var(--line);
  }

  .btn {
    font-size: var(--fs-13);
    color: var(--ink);
    background: none;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    padding: 6px 12px;
    cursor: pointer;
    text-decoration: none;
  }

  .btn.primary {
    background: var(--s2);
  }

  .btn:disabled {
    color: var(--ink3);
    cursor: default;
  }

  .tone-up {
    color: var(--up);
  }

  .tone-down {
    color: var(--down);
  }

  .tone-flat {
    color: var(--ink2);
  }
</style>
