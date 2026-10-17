<script lang="ts">
  /**
   * 포트 위험 — DESK-1018 §3.3 C3, 원천 `ui.portfolio_risk.v1`(요청 때 읽음, 시장 하나). 오늘 손익(체결 단위 — 기준 세션 몫 · 오늘 매수 ·
   * 오늘 매도, 증권사 일간 손익 정의) · 섹터 노출(평가액 기준 도넛) · 포트 베타와 베타 조정 노출 · 보유별 베타와 지수 상관 · 보유끼리의
   * 상관 격자. 계산은 전부 서버 몫이고 규칙 문장(`rules`)은 툴팁으로 — 화면은 위험 등급 · 점수를 만들지 않는다. 값이 없으면 서버 사유.
   * 계좌 주제의 새 스냅샷마다 다시 읽는다(포트폴리오 표와 같은 계기).
   */
  import { requestRuntime } from '../../data/client.svelte';
  import type { PortfolioRiskData, PortfolioRiskEnvelope, RiskDay } from '../../data/portfolioRisk';
  import type { FetchError } from '../../data/protocol';
  import type { RuntimeMarket } from '../../data/runtime';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Absent from '../../widgets/state/Absent.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import { shareText } from './ledger';
  import Section from './Section.svelte';
  import { donutArcs } from './view';

  let { market, trigger, short = null }: { market: RuntimeMarket; trigger: string; short?: string | null } = $props();

  let env = $state.raw<PortfolioRiskEnvelope | null>(null);
  let error = $state<FetchError | null>(null);
  let seq = 0;

  function load() {
    const mine = ++seq;
    void requestRuntime({ kind: 'portfolioRisk', market }).then((outcome) => {
      if (mine !== seq) return;
      if (outcome.kind === 'error') {
        error = outcome.error;
        return;
      }
      error = null;
      if (outcome.env.schema === 'ui.portfolio_risk.v1') env = outcome.env;
    });
  }

  $effect(() => {
    void trigger;
    load();
  });

  const d = $derived<PortfolioRiskData | null>(env !== null && env.data.market === market ? env.data : null);
  const digits = $derived(market === 'KR' ? 0 : 2);
  const unit = $derived(market === 'KR' ? '원' : ' USD');

  function money(v: number): string {
    const s = Math.abs(v).toLocaleString('ko-KR', { minimumFractionDigits: digits, maximumFractionDigits: digits });
    return `${v < 0 ? '−' : ''}${s}`;
  }
  function signed(v: number): string {
    return `${v > 0 ? '+' : ''}${money(v)}`;
  }
  const dir = (v: number | null) => (v === null ? null : v > 0 ? 'up' : v < 0 ? 'down' : 'flat');
  const fixed = (v: number, n: number) => (v < 0 ? `−${Math.abs(v).toFixed(n)}` : v.toFixed(n));

  /** 오늘 손익 칸의 툴팁 — 서버가 보낸 나눔(기준 세션 몫 · 오늘 체결)과 기준 종가. */
  function dayTip(day: RiskDay): string {
    const parts = [`세션 ${day.session} · 기준 세션 ${day.base_session}${day.base_close !== null ? ` 종가 ${money(day.base_close)}` : ''}`];
    parts.push(`기준 세션 보유 ${day.prev_qty}주 · 오늘 매수 ${day.bought}주 · 오늘 매도 ${day.sold}주`);
    parts.push(`실현 ${signed(day.realized)} · 평가 ${signed(day.unrealized)} · 수수료·세금 ${money(day.fees)} → 순 ${signed(day.net)}`);
    return parts.join('\n');
  }

  /** 섹터 조각 — 무채색 단계(색은 등락에만 쓴다). */
  const sectorArcs = $derived(d ? donutArcs(d.sectors.map((s) => ({ key: s.id, share_bp: s.weight_bp }))) : []);
  const shade = (i: number) => `color-mix(in srgb, var(--ink) ${Math.max(18, 92 - i * 14)}%, transparent)`;
  const sectorIndex = $derived(new Map((d?.sectors ?? []).map((s, i) => [s.id, i])));

  /** 상관 칸의 짙기 = |r|(부호는 숫자로만). */
  const cellBg = (r: number | null) => (r === null ? 'transparent' : `color-mix(in srgb, var(--ink) ${Math.round(Math.abs(r) * 38)}%, transparent)`);
</script>

<Section
  id="pf-risk"
  title="포트 위험 — 섹터 · 베타 · 상관 · 오늘 손익"
  meta={d?.summary.day_sessions ? { tone: 'muted', text: `오늘 = ${d.summary.day_sessions.session} · 기준 ${d.summary.day_sessions.base_session} 종가`, tip: d.rules.day } : null}
>
  {#if error && !d}
    <ErrorState {error} pending={false} onretry={load} />
  {:else if !d}
    <SkLines lines={4} />
  {:else if d.account_id === null}
    <Absent what="포트 위험" reason={d.account_blank_reason} {short} />
  {:else}
    {@const s = d.summary}
    <dl class="sum">
      <div>
        <dt use:tip={d.rules.day}>오늘 손익</dt>
        {#if s.day_gross !== null}
          <dd class="tnum dir-{dir(s.day_gross)}">{signed(s.day_gross)}{unit}</dd>
          <dd class="sub tnum">수수료·세금 {s.day_fees !== null ? money(s.day_fees) : '—'} · 순 {s.day_net !== null ? signed(s.day_net) : '—'}</dd>
        {:else}
          <dd class="why">{s.day_gross_blank_reason ?? '—'}</dd>
        {/if}
      </div>
      <div>
        <dt use:tip={d.rules.beta}>포트 베타</dt>
        {#if s.portfolio_beta !== null}
          <dd class="tnum">{fixed(s.portfolio_beta, 2)}</dd>
          <dd class="sub tnum">평가액 {shareText(s.beta_coverage_bp)} 반영 · 기준 {d.benchmark.instrument_id ?? '—'}</dd>
        {:else}
          <dd class="why">{s.portfolio_beta_blank_reason ?? '—'}</dd>
        {/if}
      </div>
      <div>
        <dt use:tip={'Σ 평가액 × 베타 ÷ NAV — 지수가 1 % 움직일 때 NAV 가 움직이는 % 의 100배'}>베타 조정 노출</dt>
        {#if s.beta_adjusted_exposure_bp_of_nav !== null}
          <dd class="tnum">{shareText(s.beta_adjusted_exposure_bp_of_nav)}</dd>
          <dd class="sub tnum">NAV {s.nav !== null ? `${money(s.nav)}${unit}` : '—'}</dd>
        {:else}
          <dd class="why">{s.beta_adjusted_exposure_bp_of_nav_blank_reason ?? '—'}</dd>
        {/if}
      </div>
      <div>
        <dt use:tip={d.rules.correlation}>보유끼리 평균 상관</dt>
        {#if s.mean_pairwise_corr !== null}
          <dd class="tnum">{fixed(s.mean_pairwise_corr, 2)}</dd>
          <dd class="sub">{d.correlation.codes.length}종목 · 최근 {d.correlation.window}세션</dd>
        {:else}
          <dd class="why">{s.mean_pairwise_corr_blank_reason ?? '—'}</dd>
        {/if}
      </div>
    </dl>

    {#if d.sectors.length}
      <div class="sec">
        <svg class="donut" viewBox="0 0 100 100" role="img" aria-label="섹터 노출(평가액 기준)">
          <circle cx="50" cy="50" r="42" class="track" />
          {#each sectorArcs as a (a.key)}<path d={a.d} class="arc" style:stroke={shade(sectorIndex.get(a.key) ?? 0)} />{/each}
          <text x="50" y="48" class="c1">평가액 기준</text>
          <text x="50" y="58" class="c2 tnum">{money(s.market_value_total)}</text>
        </svg>
        <ul class="legend" use:tip={d.rules.sector}>
          {#each d.sectors as sec, i (sec.id)}
            <li><span class="sw" style:background={shade(i)} aria-hidden="true"></span>{sec.name} <span class="tnum">{shareText(sec.weight_bp)}</span> <span class="dim">{sec.holdings}종목 · {money(sec.market_value)}</span></li>
          {/each}
        </ul>
      </div>
    {/if}

    {#if d.holdings.length}
      <div class="tbl-wrap">
        <table class="tbl">
          <thead>
            <tr><th>종목</th><th>섹터</th><th class="num">평가액</th><th class="num">비중</th><th class="num" use:tip={d.rules.beta}>베타</th><th class="num" use:tip={'기준 종목과의 일간 수익률 상관(같은 창)'}>지수 상관</th><th class="num" use:tip={d.rules.day}>오늘 손익</th></tr>
          </thead>
          <tbody>
            {#each d.holdings as h (h.instrument_id)}
              <tr class:gone={!h.held}>
                {#if h.held}
                  <td>{h.name ?? h.symbol ?? h.instrument_id}{#if h.symbol}<span class="code mono">{h.symbol}</span>{/if}</td>
                  <td>{h.sector_name}</td>
                  <td class="num tnum">{money(h.market_value)}</td>
                  <td class="num tnum" use:tip={h.weight_bp_blank_reason}>{shareText(h.weight_bp)}</td>
                  <td class="num tnum" use:tip={h.beta === null ? h.beta_blank_reason : `표본 ${h.beta_sample ?? '—'}세션`}>{h.beta !== null ? fixed(h.beta, 2) : '—'}</td>
                  <td class="num tnum" use:tip={h.corr_index_blank_reason}>{h.corr_index !== null ? fixed(h.corr_index, 2) : '—'}</td>
                {:else}
                  <td>{h.symbol ?? h.instrument_id}<span class="sub">오늘 다 팖 — 실현 몫만</span></td>
                  <td colspan="5"></td>
                {/if}
                <td class="num tnum dir-{dir(h.day?.gross ?? null)}" use:tip={h.day ? dayTip(h.day) : h.day_blank_reason}>{h.day ? signed(h.day.gross) : '—'}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {:else}
      <p class="blank">열린 보유 없음</p>
    {/if}

    {#if d.excluded.length}
      <ul class="excl">
        {#each d.excluded as e (e.instrument_id)}<li><span class="mono">{e.symbol ?? e.instrument_id}</span> 빠짐 — {e.reason}</li>{/each}
      </ul>
    {/if}

    {#if d.correlation.codes.length > 1}
      {@const c = d.correlation}
      <h3 use:tip={d.rules.correlation}>보유끼리 상관(일간 수익률 · 최근 {c.window}세션)</h3>
      <div class="tbl-wrap">
        <table class="corr" aria-label="보유끼리 상관 격자">
          <thead><tr><th></th>{#each c.codes as code (code)}<th class="mono">{code}</th>{/each}</tr></thead>
          <tbody>
            {#each c.matrix as row, i (c.codes[i])}
              <tr>
                <th class="mono">{c.codes[i]}</th>
                {#each row as r, j (c.codes[j])}
                  <td class="tnum" class:diag={i === j} style:background={i === j ? 'transparent' : cellBg(r)} use:tip={r === null ? `겹치는 일간 수익률이 ${c.min}개 미만 — 상관 없음` : null}>{i === j ? '' : r === null ? '·' : fixed(r, 2)}</td>
                {/each}
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      {#if c.pairs_insufficient > 0}<p class="dim note">겹침 부족 쌍 {c.pairs_insufficient}개 — 빈 칸(·)</p>{/if}
    {/if}

    {#if d.row_defects.length}
      <ul class="excl">
        {#each d.row_defects as r (r.table + r.key)}<li>{r.key} — {r.reason}</li>{/each}
      </ul>
    {/if}
  {/if}
</Section>

<style>
  .sum {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(150px, 1fr));
    gap: 10px 20px;
    margin: 0 0 12px;
  }

  .sum dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .sum dd {
    margin: 2px 0 0;
    font-size: var(--fs-16);
    color: var(--ink);
  }

  .sum dd.sub {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .sum dd.why {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  .sec {
    display: flex;
    flex-wrap: wrap;
    gap: 12px 20px;
    align-items: center;
    margin-bottom: 12px;
  }

  .donut {
    width: 132px;
    height: 132px;
    flex: none;
  }

  .donut .track {
    fill: none;
    stroke: var(--line);
    stroke-width: 1;
  }

  .donut .arc {
    fill: none;
    stroke-width: 9;
    stroke-linecap: butt;
  }

  .donut text {
    text-anchor: middle;
    fill: var(--ink);
  }

  .donut .c1 {
    font-size: 7px;
    fill: var(--ink3);
  }

  .donut .c2 {
    font-size: 8px;
  }

  .legend {
    display: grid;
    gap: 4px;
    padding: 0;
    margin: 0;
    list-style: none;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .sw {
    display: inline-block;
    width: 8px;
    height: 8px;
    margin-right: 6px;
    border-radius: 50%;
  }

  .tbl-wrap {
    overflow-x: auto;
  }

  .tbl {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-13);
  }

  .tbl th {
    text-align: left;
    font-weight: 500;
    color: var(--ink3);
    padding: 4px 8px 4px 0;
    border-bottom: 1px solid var(--line);
    white-space: nowrap;
  }

  .tbl td {
    padding: 5px 8px 5px 0;
    border-bottom: 1px solid var(--line);
    color: var(--ink);
  }

  .tbl .num {
    text-align: right;
  }

  .tbl tr.gone td {
    color: var(--ink3);
  }

  .code {
    margin-left: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .sub {
    margin-left: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .excl {
    margin: 8px 0 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  h3 {
    margin: 16px 0 6px;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink2);
  }

  .corr {
    border-collapse: separate;
    border-spacing: 2px;
    font-size: var(--fs-12);
  }

  .corr th {
    font-weight: 400;
    color: var(--ink3);
    padding: 2px 4px;
    white-space: nowrap;
  }

  .corr td {
    min-width: 44px;
    text-align: center;
    padding: 4px 2px;
    color: var(--ink);
    border-radius: 2px;
  }

  .corr td.diag {
    color: var(--ink3);
  }

  .note,
  .blank {
    margin: 6px 0 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .dim {
    color: var(--ink3);
  }
</style>
