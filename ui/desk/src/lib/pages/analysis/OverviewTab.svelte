<script lang="ts">
  /**
   * 종합(기본 탭, §5.4) — A1 차트 + 레벨 · A2 시나리오 A·B·C(러너 사실 그대로) · A3 해석 요약 · A4 핵심 수치 · A5 내 포지션.
   * A3 순서 = 규칙 기반(지평 점수·슬리브 신호 — §23 생산자가 저장한 값 그대로, 없으면 서버 공백 줄) → 최신 공시 4단(원문 기반) → AI 보조(공시 원문 요약, 표기).
 * A4 외국인·기관 = §23 국장 종목 수급 파일의 최신 정산 행(그 날짜와 함께) · 장중 추정 가집계(확정치 아님) — 미장은 서버 공백 줄.
   * A4 는 판독줄 — 값은 분석 정본 원값, 결측은 서버 사유. 52주 위치·등락처럼 생산자가 없는 칸은 공백 줄(화면이 계산하지 않음).
   */
  import type { BotEnvelope, ChartEnvelope, OverviewBody } from '../../data/instrument';
  import type { FetchError } from '../../data/protocol';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Term from '../../widgets/Term.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import StaleChip from '../../widgets/state/StaleChip.svelte';
  import Section from '../auto/Section.svelte';
  import { bpText, rText } from '../../data/valuation';
  import { decimalText, markCell } from '../auto/view';
  import ChartPanel from './ChartPanel.svelte';
  import EventItem from './EventItem.svelte';
  import ScenarioCard from './ScenarioCard.svelte';
  import { field, levelsOf, numberText, slotOfLevel } from './view';

  let {
    market,
    symbol,
    body,
    chart,
    chartError,
    chartPending,
    bot,
    evidenceHref,
    identity,
    onchartretry,
  }: {
    market: 'KR' | 'US';
    symbol: string;
    body: OverviewBody | null;
    chart: ChartEnvelope | null;
    chartError: FetchError | null;
    chartPending: boolean;
    bot: BotEnvelope | null;
    evidenceHref: string;
    identity: Readonly<Record<string, unknown>> | null;
    onchartretry: () => void;
  } = $props();

  const b = $derived(bot?.data ?? null);
  const cards = $derived(b?.scenario_cards ?? []);
  const levels = $derived(b ? levelsOf(cards, b.positions) : []);
  const marks = $derived(body?.disclosure_marks.filter((m) => m.date !== null).map((m) => ({ id: m.id, date: m.date as string, label: m.title ?? m.id })) ?? []);
  let activeSlot = $state<string | null>(null);

  const snap = $derived(body?.snapshot.value ?? null);
  const val = $derived(body?.valuation.value ?? null);
  const derivedMetrics = $derived(body?.derived.value ?? null);
  const capKrw = $derived(field(identity, 'market_cap_krw'));
  const capUsd = $derived(field(identity, 'market_cap_usd'));

  function openEvent(id: string) {
    overlays.open('modal', { type: 'instrumentEvent', market, symbol, id });
  }

  function openPosition(id: string, e: Event) {
    overlays.open('drawer', { type: 'runtimePosition', id }, { returnFocus: e.currentTarget as HTMLElement });
  }

  /** 순매수 수량(주) — 부호 그대로, 없으면 —. */
  function qty(value: number | null): string {
    return value === null ? '—' : `${value > 0 ? '+' : value < 0 ? '−' : ''}${numberText(Math.abs(value))}`;
  }

  /** 판독줄 한 칸 — 값이 없으면 사유(흐림). */
  function kv(value: unknown): string {
    return value === null || value === undefined ? '—' : typeof value === 'number' ? numberText(value) : String(value);
  }
</script>

<div class="grid">
  <div class="a1">
    <Section id="a1" eyebrow="A1" title="차트 + 레벨">
      <ChartPanel
        env={chart}
        error={chartError}
        pending={chartPending}
        {levels}
        {marks}
        onretry={onchartretry}
        onlevel={(key) => (activeSlot = slotOfLevel(key))}
        onmark={openEvent}
      />
      <p class="legend">선 = 러너 시나리오 진입·손절·목표와 보유 평단·손절(러너 값 그대로) · ▼ = 공시 접수일 · 지지/저항·패턴은 생산자가 없어 그리지 않음</p>
    </Section>
  </div>

  <div class="a2">
    <Section id="a2" eyebrow="A2" title="시나리오 A · B · C" meta={b ? { tone: b.runtime_source.status === 'READY' ? 'ok' : 'warn', text: `러너 ${b.runtime_source.status === 'READY' ? '원천 준비' : (b.runtime_source.blank_reason ?? b.runtime_source.status)}` } : null}>
      {#if b}
        {#each cards as card (card.slot)}
          <ScenarioCard {card} gaps={b.gaps} active={activeSlot === card.slot} />
        {:else}
          <Blank reason={b.scenario_blank_reason} />
        {/each}
        {#if b.scenario_cards_total_count > cards.length}
          <p class="more">시나리오 {b.scenario_cards_total_count}건 중 {cards.length}건 — 나머지는 시나리오 탭</p>
        {/if}
      {:else}
        <p class="dim">러너 사실을 받는 중</p>
      {/if}
    </Section>
  </div>

  <div class="a3">
    <Section id="a3" eyebrow="A3" title="해석 요약" action={{ href: evidenceHref, label: '근거 보기 →' }}>
      {#if body}
        {#if body.horizon_scores}
          {@const hs = body.horizon_scores}
          <h3 class="sub">지평 점수 <span class="dim">— <Term domain="authority" code={hs.authority} /> · <Term domain="authority" code={hs.aggregation_rule} />{#if hs.pit_cutoff} · 분석 기준 {kstStamp(hs.pit_cutoff, now.minute)}{/if}</span></h3>
          <dl class="read">
            {#each hs.scores as h (h.horizon)}
              <div>
                <dt><Term domain="scoreHorizon" code={h.horizon} /></dt>
                <dd class="tnum">
                  {#if h.score.score !== null}<b>{numberText(h.score.score)}</b>{#if h.score.grade} · {h.score.grade}{/if} ·{/if}
                  <Term domain="horizonStatus" code={h.score.status} />
                  {#if h.score.coverage !== null}<span class="dim"> · 근거 {Math.round(h.score.coverage * 100)}%{#if h.score.minimum_coverage !== null}/{Math.round(h.score.minimum_coverage * 100)}%{/if}</span>{/if}
                </dd>
              </div>
              {#if h.score.hard_gates.length || h.score.missing_evidence.length}
                <p class="why">
                  {#each h.score.hard_gates as g (g)}<span class="gate"><Term domain="researchCode" code={g} /></span> {/each}
                  {#if h.score.missing_evidence.length}빠진 근거 — {#each h.score.missing_evidence as m, i (m)}{i ? ' · ' : ''}<Term domain="researchCode" code={m} />{/each}{/if}
                </p>
              {/if}
            {/each}
          </dl>
        {/if}
        {#if body.sleeves}
          <h3 class="sub">슬리브 신호 · 반대 근거 <span class="dim">— 관찰 전용(매수 권한 아님)</span></h3>
          {#each body.sleeves as s, i (s.sleeve ?? i)}
            <div class="sleeve">
              <p><b><Term domain="researchSleeve" code={s.sleeve} /></b> · <Term domain="sleeveStatus" code={s.status} />{#if s.score !== null}<span class="tnum dim"> · {numberText(s.score)}</span>{/if}</p>
              {#if s.observed_signals.length}<p class="why">신호 — {#each s.observed_signals as c, j (c)}{j ? ' · ' : ''}<Term domain="researchCode" code={c} />{/each}</p>{/if}
              {#if s.counter_evidence.length}<p class="why counter">반대 근거 — {#each s.counter_evidence as c, j (c)}{j ? ' · ' : ''}<Term domain="researchCode" code={c} />{/each}</p>{/if}
              {#if s.missing_capabilities.length}<p class="why">빠진 능력 — {#each s.missing_capabilities as c, j (c)}{j ? ' · ' : ''}<Term domain="researchCode" code={c} />{/each}</p>{/if}
            </div>
          {/each}
        {/if}
        {#each body.gaps.filter((g) => g.field === 'horizon_decision_scores' || g.field === 'investment_sleeves') as g (g.field)}
          <ContractGap field={g.field === 'horizon_decision_scores' ? '지평 점수' : '슬리브 신호·반대 근거'} reason={g.reason} />
        {/each}
        <h3 class="sub">최신 공시 — 원문 기반 4단</h3>
        {#each body.latest_disclosures as ev (ev.id)}
          <EventItem event={ev} {market} {symbol} />
        {:else}
          <Blank reason="분석 정본에 공시 없음" compact />
        {/each}
        {#if body.disclosure_total > body.latest_disclosures.length}
          <p class="more">공시 {body.disclosure_total}건 중 최신 {body.latest_disclosures.length}건 — 전체는 공시·뉴스 탭</p>
        {/if}
        {#if body.business_summary.text}
          <h3 class="sub">사업 개요(원문)</h3>
          <p class="biz">{body.business_summary.text}</p>
        {/if}
      {:else}
        <p class="dim">분석 정본을 받는 중</p>
      {/if}
    </Section>
  </div>

  <div class="a4">
    <Section id="a4" eyebrow="A4" title="핵심 수치">
      {#if body}
        <dl class="read">
          <div><dt>분석 기준가</dt><dd class="tnum">{kv(field(snap, 'price'))} {kv(field(snap, 'price_currency')) === '—' ? '' : kv(field(snap, 'price_currency'))}</dd></div>
          <div><dt>시가총액</dt><dd class="tnum">{capKrw !== null ? `${kv(capKrw)} 원` : capUsd !== null ? `${kv(capUsd)} USD` : '—'}</dd></div>
          <div><dt>PER</dt><dd class="tnum">{kv(field(val, 'per'))}</dd></div>
          <div><dt>PBR</dt><dd class="tnum">{kv(field(val, 'pbr'))}</dd></div>
          <div><dt>EPS</dt><dd class="tnum">{kv(field(val, 'eps'))}</dd></div>
          <div><dt>52주 고·저</dt><dd class="tnum">{body.week52.high === null ? '—' : `${numberText(body.week52.high)} · ${numberText(body.week52.low)}`}</dd></div>
          {#if b?.current}
            {@const cur = markCell(b.current, now.ms)}
            <div><dt>현재가(러너)</dt><dd class="tnum" class:stale={cur.stale} use:tip={cur.tip}>{cur.text}</dd></div>
          {/if}
          {#if b?.week52}
            {@const w = b.week52}
            <div><dt>52주 위치(러너 · 완료 일봉)</dt><dd class="tnum" use:tip={w.blank_reason ?? (w.high ? `고 ${decimalText(w.high)}(${w.high_date ?? '—'}) · 저 ${decimalText(w.low ?? '')}(${w.low_date ?? '—'}) · ${w.sessions ?? '—'}세션` : null)}>{w.position_bp !== null ? bpText(w.position_bp) : '—'}</dd></div>
          {/if}
          <div><dt>피오트로스키</dt><dd class="tnum">{body.piotroski.f_score === null ? '—' : `${body.piotroski.f_score} / ${body.piotroski.coverage ?? '—'} (${body.piotroski.current_period ?? '—'})`}</dd></div>
          <div><dt>거래대금(마지막 일봉)</dt><dd class="tnum">{chart?.data.bars?.at(-1)?.turnover ? decimalText(chart.data.bars.at(-1)?.turnover ?? '') : '—'}</dd></div>
        </dl>
        {#if body.snapshot.health === 'STALE'}<p><StaleChip asOf={body.snapshot.as_of} /></p>{/if}
        {#if body.week52.blank_reason}<p class="why">52주 고·저 — {body.week52.blank_reason}</p>{/if}
        {#if body.piotroski.blank_reason}<p class="why">피오트로스키 — {body.piotroski.blank_reason}</p>{/if}
        {#if !chart?.data.bars?.at(-1)?.turnover && chart}<p class="why">거래대금 — 마지막 일봉에 거래대금 칸이 없음</p>{/if}
        {#if capKrw === null && capUsd === null}<p class="why">시가총액 — 분석 정본 기업 정보에 시총 없음</p>{/if}
        {#if field(derivedMetrics, 'drawdown') !== null}
          {@const dd = field(derivedMetrics, 'drawdown')}
          <p class="why tnum">고점 대비 — 최고 종가 {kv(field(dd, 'peak_close'))}({kv(field(dd, 'peak_close_date'))}) 대비 {kv(field(dd, 'drawdown_from_close_pct'))}% · 생산자 파생 지표</p>
        {/if}
        {#if body.investor_latest}
          {@const iv = body.investor_latest}
          <p class="why tnum">
            외국인·기관 <b>{iv.date ?? '—'}</b> 정산 — 외국인 {qty(iv.foreign_net_qty)} · 기관 {qty(iv.institution_net_qty)} · 개인 {qty(iv.individual_net_qty)}주
            <span use:tip={`금액 ${iv.value_unit ?? '단위 미상'} — 외국인 ${numberText(iv.foreign_net_value)} · 기관 ${numberText(iv.institution_net_value)} · 원천 ${iv.source ?? '—'}${iv.decomposed === false ? ' (3분류 폴백 — 기관 분해 없음)' : ''}`}>· 금액({iv.value_unit === 'KIS_TR_PBMN' ? '백만원' : (iv.value_unit ?? '단위 미상')}) 외국인 {numberText(iv.foreign_net_value)} · 기관 {numberText(iv.institution_net_value)}</span>
          </p>
        {/if}
        {#if body.investor_estimate && body.investor_estimate.rows.length}
          {@const est = body.investor_estimate}
          {@const last = est.rows.at(-1)}
          <p class="why tnum" use:tip={est.basis ?? ''}>장중 추정 가집계({est.session_date ?? '—'} · 확정치 아님) — 외국인 {qty(last?.foreign_qty ?? null)} · 기관 {qty(last?.institution_qty ?? null)}주</p>
        {/if}
        {#if b?.week52 && b.week52.position_bp === null}<p class="why">52주 위치(러너) — {b.week52.position_blank_reason ?? b.week52.blank_reason ?? '사유 미제공'}</p>{/if}
        {#each body.gaps.filter((g) => (g.field === 'week52_position' && b?.week52?.position_bp === undefined) || g.field === 'investor_today') as g (g.field)}
          <ContractGap field={g.field === 'week52_position' ? '52주 위치' : '외국인·기관 오늘'} reason={g.reason} compact />
        {/each}
        <ContractGap field="등락" reason="실시간 시세 조회 모델 없음 — 분석 기준가만" compact />
        {#if body.snapshot.as_of}<p class="why tnum">가격 근거 as-of {kstStamp(body.snapshot.as_of, now.minute)}</p>{/if}
      {:else}
        <p class="dim">분석 정본을 받는 중</p>
      {/if}
    </Section>
  </div>

  <div class="a5">
    <Section id="a5" eyebrow="A5" title="내 포지션">
      {#if b}
        {#each b.positions as p (p.position_id)}
          <button type="button" class="pos" onclick={(e) => openPosition(p.position_id, e)}>
            <span>Shadow 보유 <b class="tnum">{decimalText(p.qty)}</b>주 · 평단 <b class="tnum">{decimalText(p.avg_price)}</b></span>
            <span class="dim">손절 {p.stop ? decimalText(p.stop) : '—'} · <Term domain="positionPhase" code={p.phase} /> · {p.strategy}</span>
            {#if p.valuation}
              <span class="tnum" use:tip={p.valuation.blank_reason ?? p.valuation.r_blank_reason}>평가 손익(청산 수수료 뺌) {p.valuation.unrealized_net ? decimalText(p.valuation.unrealized_net) : '—'} · {rText(p.valuation.r_multiple_bp) ?? 'R —'}</span>
            {/if}
          </button>
        {:else}
          <p class="dim" use:tip={b.tracked_blank_reason}>{b.tracked === false ? '러너 유니버스 밖 — Shadow 보유 없음' : 'Shadow 보유 없음'}</p>
        {/each}
        {#each b.gaps.filter((g) => g.field === 'unrealized_pnl' || g.field === 'manual_position') as g (g.field)}
          <ContractGap field={g.field === 'unrealized_pnl' ? '평가 손익' : '실계좌 보유'} reason={g.reason} compact />
        {/each}
      {:else}
        <p class="dim">러너 사실을 받는 중</p>
      {/if}
    </Section>
  </div>
</div>

<style>
  .stale {
    color: var(--warn);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(12, minmax(0, 1fr));
    gap: var(--sp-24) var(--gutter);
  }

  .a1 {
    grid-column: span 8;
  }

  .a2 {
    grid-column: span 4;
  }

  .a3 {
    grid-column: span 6;
  }

  .a4,
  .a5 {
    grid-column: span 3;
  }

  @media (max-width: 1100px) {
    .a1,
    .a2,
    .a3,
    .a4,
    .a5 {
      grid-column: 1 / -1;
    }
  }

  .legend,
  .more,
  .why,
  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .sub {
    margin-top: 12px;
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink3);
  }

  .biz {
    font-size: var(--fs-14);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .read {
    display: grid;
    gap: 4px;
  }

  .read div {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    min-height: var(--kv-row-h);
    align-items: baseline;
    border-bottom: 1px solid var(--line);
  }

  dt {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  dd {
    font-size: var(--fs-14);
    color: var(--ink);
    text-align: right;
  }

  .sleeve {
    padding: 6px 0;
    border-bottom: 1px solid var(--line);
  }

  .sleeve p {
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .counter {
    color: var(--ink2);
  }

  .gate {
    color: var(--warn);
  }

  .pos {
    display: grid;
    gap: 2px;
    width: 100%;
    padding: 8px 0;
    text-align: left;
    font-size: var(--fs-14);
    color: var(--ink);
    border-top: 1px solid var(--line);
  }

  .pos:hover b {
    text-decoration: underline;
  }
</style>
