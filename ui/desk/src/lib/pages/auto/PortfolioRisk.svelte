<script lang="ts">
  /**
   * 포트 위험 — DESK-1018 §3.3 C3, 원천 `ui.portfolio_risk.v1`(요청 때 읽음, 시장 하나). 오늘 손익(체결 단위 — 기준 세션 몫 · 오늘 매수 ·
   * 오늘 매도, 증권사 일간 손익 정의) · 섹터 노출(평가액 기준 도넛) · 포트 베타와 베타 조정 노출 · 보유별 베타와 지수 상관 · 보유끼리의
   * 상관 격자. 계산은 전부 서버 몫이고 규칙 문장(`rules`)은 툴팁으로 — 화면은 위험 등급 · 점수를 만들지 않는다. 값이 없으면 서버 사유.
   * 배치(DESK-1018 §3.3): 요약 한 줄 → 왼쪽 섹터 도넛 | 가운데 보유별 강약 표(종목 · 비중 · 오늘 % · 지수 대비 %p · 섹터 대비 %p · 베타 ·
   * 기여) | 오른쪽 상관 격자. 강약의 지수·섹터 값은 서버가 요청 때 지도 장중 스윕 저장소에서 읽는다 — 이 패널의 전용 WS 주제는 없고,
   * 계좌 주제(WS 무효화)의 새 스냅샷마다 다시 읽는다(포트폴리오 표와 같은 계기 — 러너 기준가가 움직일 때마다).
   */
  import { NO_REASON } from '../../blank';
  import { requestRuntime } from '../../data/client.svelte';
  import type { PortfolioRiskData, PortfolioRiskEnvelope, RiskDay, RiskSource } from '../../data/portfolioRisk';
  import type { FetchError } from '../../data/protocol';
  import type { RuntimeMarket } from '../../data/runtime';
  import { kstHm, pct, signed as signedNum } from '../../format';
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

  /** %p — 서버가 뺀 값 그대로(부호 · 소수 둘째 자리). */
  const pp = (v: number) => `${signedNum(v)}%p`;
  /** 스윕 원천의 이름(서버 값을 붙여 읽을 뿐). */
  function sourceText(s: RiskSource | null, fallback: string): string {
    if (s === null) return fallback;
    if (s.kind === 'KIS_INDEX') return `업종지수 ${s.id}${s.name ? ` ${s.name}` : ''}`;
    if (s.kind === 'SECTOR_ETF') return `섹터 ETF ${s.id}${s.name ? `(${s.name})` : ''}`;
    return s.id;
  }
  const SWEEP_WORD: Record<PortfolioRiskData['strength']['sweep_status'], string> = {
    LIVE: '장중',
    STALE: '지연',
    CLOSED: '마지막 정규장',
    NOT_READY: '스윕 없음',
  };
  /** 강약 표 머리 한 줄 — 기준 종목 오늘 % 와 스윕 상태(서버 값). */
  function strengthHead(x: PortfolioRiskData): { text: string; tip: string } {
    const st = x.strength;
    const bench = x.benchmark.instrument_id ?? sourceText(st.benchmark_source, '기준 종목');
    const benchText = st.benchmark_today_pct !== null ? `${bench} 오늘 ${pct(st.benchmark_today_pct)}` : `${bench} 오늘 % 없음`;
    const at = st.sweep_as_of ? ` · ${kstHm(st.sweep_as_of)}` : '';
    const tips = [x.rules.strength];
    if (st.benchmark_today_pct === null) tips.unshift(st.benchmark_today_pct_blank_reason ?? NO_REASON);
    else if (st.benchmark_at) tips.unshift(`${sourceText(st.benchmark_source, bench)} · ${kstHm(st.benchmark_at)} 수신`);
    if (st.sweep_status_reason) tips.unshift(st.sweep_status_reason);
    return { text: `${benchText} · 스윕 ${SWEEP_WORD[st.sweep_status]}${at}`, tip: tips.join('\n') };
  }
  function todayTip(h: { mark_price: number | null; mark_as_of: string | null; base_close: number | null; today_pct_blank_reason: string | null; today_pct: number | null }): string {
    if (h.today_pct === null) return h.today_pct_blank_reason ?? NO_REASON;
    const at = h.mark_as_of ? ` · ${kstHm(h.mark_as_of)}` : '';
    return `러너 기준가 ${h.mark_price !== null ? money(h.mark_price) : '—'}${at} ÷ 기준 종가 ${h.base_close !== null ? money(h.base_close) : '—'} − 1`;
  }

  /** 상관 칸의 짙기 = |r|(부호는 숫자로만). */
  const cellBg = (r: number | null) => (r === null ? 'transparent' : `color-mix(in srgb, var(--ink) ${Math.round(Math.abs(r) * 38)}%, transparent)`);
</script>

<Section
  id="pf-risk"
  title="포트 위험 — 섹터 · 강약 · 베타 · 상관 · 오늘 손익"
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

    <div class="board">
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

      <div class="centre">
        {#if d.holdings.length}
          {@const head = strengthHead(d)}
          <h3 use:tip={head.tip}>보유별 강약 <span class="dim tnum">{head.text}</span></h3>
          <div class="tbl-wrap">
            <table class="tbl" aria-label="보유별 강약">
              <thead>
                <tr>
                  <th>종목</th>
                  <th class="num">비중</th>
                  <th class="num" use:tip={d.rules.strength}>오늘 %</th>
                  <th class="num" use:tip={d.rules.strength}>지수 대비</th>
                  <th class="num" use:tip={d.rules.strength}>섹터 대비</th>
                  <th class="num" use:tip={d.rules.beta}>베타</th>
                  <th class="num" use:tip={d.rules.day}>기여 {market === 'KR' ? '₩' : '$'}</th>
                </tr>
              </thead>
              <tbody>
                {#each d.holdings as h (h.instrument_id)}
                  <tr class:gone={!h.held}>
                    {#if h.held}
                      <td>{h.name ?? h.symbol ?? h.instrument_id}{#if h.symbol}<span class="code mono">{h.symbol}</span>{/if}<span class="line">{h.sector_name}</span></td>
                      <td class="num tnum" use:tip={h.weight_bp === null ? h.weight_bp_blank_reason : `평가액 ${money(h.market_value)}${unit}`}>{shareText(h.weight_bp)}</td>
                      <td class="num tnum dir-{dir(h.today_pct)}" use:tip={todayTip(h)}>{h.today_pct !== null ? pct(h.today_pct) : '—'}</td>
                      <td class="num tnum dir-{dir(h.vs_index_pp)}" use:tip={h.vs_index_pp === null ? (h.vs_index_pp_blank_reason ?? NO_REASON) : `${d.benchmark.instrument_id ?? '기준 종목'} 오늘 ${d.strength.benchmark_today_pct !== null ? pct(d.strength.benchmark_today_pct) : '—'}`}>{h.vs_index_pp !== null ? pp(h.vs_index_pp) : '—'}</td>
                      <td class="num tnum dir-{dir(h.vs_sector_pp)}" use:tip={h.vs_sector_pp === null ? (h.vs_sector_pp_blank_reason ?? NO_REASON) : `${sourceText(h.sector_source, '섹터')} 오늘 ${h.sector_today_pct !== null ? pct(h.sector_today_pct) : '—'}${h.sector_at ? ` · ${kstHm(h.sector_at)} 수신` : ''}`}>{h.vs_sector_pp !== null ? pp(h.vs_sector_pp) : '—'}</td>
                      <td class="num tnum" use:tip={h.beta === null ? h.beta_blank_reason : `표본 ${h.beta_sample ?? '—'}세션 · 지수 상관 ${h.corr_index !== null ? fixed(h.corr_index, 2) : `없음 — ${h.corr_index_blank_reason ?? NO_REASON}`}`}>{h.beta !== null ? fixed(h.beta, 2) : '—'}</td>
                    {:else}
                      <td>{h.symbol ?? h.instrument_id}<span class="line">오늘 다 팖 — 실현 몫만</span></td>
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
      </div>

      {#if d.correlation.codes.length > 1}
        {@const c = d.correlation}
        <div class="right">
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
        </div>
      {/if}
    </div>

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

  /* 한국 관례: 상승 빨강 · 하락 파랑 — 칸 기본 글자색(.sum dd · .tbl td)보다 구체적으로. */
  .sum dd.dir-up,
  .tbl td.dir-up {
    color: var(--up);
  }

  .sum dd.dir-down,
  .tbl td.dir-down {
    color: var(--down);
  }

  /* 왼쪽 도넛 | 가운데 강약 표 | 오른쪽 상관 격자 — 좁으면 아래로 내려 쌓인다. */
  .board {
    display: flex;
    flex-wrap: wrap;
    gap: 16px 28px;
    align-items: flex-start;
  }

  .centre {
    flex: 3 1 460px;
    min-width: 0;
  }

  .right {
    flex: 1 1 260px;
    min-width: 0;
  }

  .sec {
    flex: 0 1 220px;
    display: flex;
    flex-direction: column;
    gap: 12px;
    align-items: flex-start;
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

  .line {
    display: block;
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

  .centre h3,
  .right h3 {
    margin-top: 0;
  }

  h3 .dim {
    margin-left: 6px;
    font-weight: 400;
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
