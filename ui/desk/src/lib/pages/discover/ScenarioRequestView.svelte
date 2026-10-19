<script lang="ts">
  /**
   * `ui.scenario_request.v1` 한 건(러너 S04 규칙을 lake 완료 일봉으로 지금 계산한 분석용 시나리오 — 봇 후보·주문 없음)을 그린다.
   * 종목분석 [시나리오 보기]와 종합 전망의 S04 칸이 쓴다. 성립·불성립·미달 조건은 서버 값만 쓴다(표현만).
   */
  import type { ScenarioRequest } from '../../data/scenarioRequest';
  import { NO_REASON } from '../../blank';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Term from '../../widgets/Term.svelte';
  import { priceText } from './view';
  import StopLadder from '../auto/StopLadder.svelte';
  import { pairOfKey } from '../../data/setups';
  import { setupName } from '../analysis/setups';
  import { say } from '../../glossary';

  let { s, market }: { s: ScenarioRequest; market: 'KR' | 'US' } = $props();

  const num = (v: string | null | undefined): number | null => (v === null || v === undefined || v === '' ? null : Number(v));
  const pxs = (v: string | null | undefined) => priceText(num(v), market);
  const bpPct = (bp: number | null) => (bp === null ? '—' : `${(bp / 100).toFixed(2)}%`);
  const nf1 = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 1 });

  /** 러너가 만든 시나리오(G-01) — S04 돌파 문구·사이징·만료 규칙을 쓰지 않는다. */
  const runnerScenario = $derived(s.scenario?.kind === 'RUNNER_SCENARIO');
  /** 셋업 범위 `D1_SETUP_<셋업>_<T>` → 셋업 이름(용어집) — 모양이 아니면 원문. */
  function scopeName(scope: string | null): string | null {
    if (!scope) return null;
    const pair = pairOfKey(scope.replace(/^D1_SETUP_/, ''));
    return pair ? setupName(pair) : scope;
  }

  function detFact(facts: Readonly<Record<string, string | number | boolean | null>> | null, key: string): string {
    const v = facts?.[key];
    if (v === null || v === undefined) return '—';
    if (typeof v === 'number') return nf1.format(v);
    return String(v);
  }
</script>

<div class="srv">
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
        {#if runnerScenario}
          <dt>유형</dt>
          <dd>
            {sc.strategy_id ? say('strategy', sc.strategy_id, sc.strategy_id) : say('scenarioVerdict', 'RUNNER_SCENARIO')}{#if scopeName(sc.structural_scope)} · {scopeName(sc.structural_scope)}{/if}
            {#if sc.state} · <Term domain="scenarioState" code={sc.state} />{/if}
            {#if sc.wait_label}<span class="dim"> · {sc.wait_label}</span>{/if}
          </dd>
          <dt>진입 · 무효선 · 손절</dt>
          <dd>
            <StopLadder entry={sc.entry} x={sc.floor} h={sc.stop} unit={market === 'US' ? ' USD' : '원'} />
            {#if sc.entry_distance_bp !== null}<span class="dim">진입가는 마지막 종가 대비 {bpPct(sc.entry_distance_bp)}</span>{/if}
          </dd>
          <dt>목표·청산</dt>
          <dd>{sc.target ? pxs(sc.target) : '목표가 없음 — 추적 청산'} <span class="dim small">(러너 셋업 값 그대로)</span></dd>
          <dt>유효기간</dt>
          <dd>{sc.expiry_at ? kstStamp(sc.expiry_at, now.minute) : '—'} <span class="dim small">(러너 후보 유효기간)</span></dd>
        {:else}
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
          {#if s.exits && s.exits.grammar === 'SWING_LADDER'}
            <span class="dim small"
              >(보유 기간·고정 익절 없음 · 손절선은 올리기만 — {s.exits.ladder_intraday_tf} 확정 저점이 평단 위면 본절 · {s.exits.ladder_breakeven_fallback_mfe_r}R 수익이면 본절(평단 + {Number(s.exits.breakeven_cost_bps ?? s.exits.ladder_breakeven_cost_bps) / 100}%{s.exits.breakeven_cost_basis === 'MARKET_ROUND_TRIP' ? ' — 시장 왕복 비용, 플레이북 관리' : ''}) · 일봉 높은 저점 − {s.exits.ladder_cushion_atr} ATR · 불타기 = 손절선이 평단 위이고 높은 저점 뒤 직전 고점을 넘을 때 직전 매수의 {Math.round(Number(s.exits.pyramid_size_ratio) * 100)}%, 최대 {s.exits.pyramid_max_adds}회)</span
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
        {/if}
      </dl>
    {/if}
    {#if s.gates.length}
      <ul class="gates small tnum">
        {#each s.gates as g (g.gate)}
          <li><span class={g.passed === false ? 'miss' : 'ok'}>{g.passed === false ? '미달' : g.passed ? '통과' : `판정 — ${NO_REASON}`}</span> <Term domain="scenarioGate" code={g.gate} /> <span class="dim">— {g.rule}{g.measured_bp !== null ? ` · 측정 ${bpPct(g.measured_bp)}` : ''}</span></li>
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
</div>

<style>
  .srv {
    display: grid;
    gap: 6px;
    min-width: 0;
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

  ul {
    display: grid;
    gap: 3px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .dim {
    color: var(--ink3);
  }

  .small {
    font-size: var(--fs-12);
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

  .ok {
    color: var(--ink);
    font-size: var(--fs-12);
  }

  .miss {
    color: var(--ink3);
    font-size: var(--fs-12);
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
</style>
