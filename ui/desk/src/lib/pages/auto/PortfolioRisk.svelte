<script lang="ts">
  /**
   * 포트 위험 — DESK-1018 §3.3 C3, 원천 `ui.portfolio_risk.v1`(요청 때 읽음, 시장 하나 — 읽기는 PortfolioTab 이 한 번 하고 같은 답을
   * 보유 · 주문 표와 이 패널이 나눠 쓴다). 오늘 손익(체결 단위 — 기준 세션 몫 · 오늘 매수 · 오늘 매도, 증권사 일간 손익 정의) · 기준 지수
   * 오늘 · 섹터 노출(평가액 기준 도넛) · 포트 베타와 베타 조정 노출 · 보유끼리의 상관 격자. 계산은 전부 서버 몫이고 규칙 문장(`rules`)은
   * 툴팁으로 — 화면은 위험 등급 · 점수를 만들지 않는다. 값이 없으면 서버 사유.
   * 종목별 칸(비중 · 오늘 % · 지수 대비 · 섹터 대비 · 베타 · 기여)은 보유 · 주문 표 한 곳에만 있다(정민님 10-22 — 같은 보유를 두 표로
   * 보이지 않는다). 여기에는 포트 전체의 수와 섹터 · 상관만.
   */
  import { NO_REASON } from '../../blank';
  import type { PortfolioRiskData, RiskSource } from '../../data/portfolioRisk';
  import type { FetchError } from '../../data/protocol';
  import type { RuntimeMarket } from '../../data/runtime';
  import { kstHm, pct } from '../../format';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Absent from '../../widgets/state/Absent.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import { shareText } from './ledger';
  import Section from './Section.svelte';
  import { donutArcs } from './view';

  let {
    market,
    d,
    error = null,
    onretry,
    short = null,
  }: {
    market: RuntimeMarket;
    /** 그 시장의 포트 위험 답(부모가 읽음) — 받는 중이면 null. */
    d: PortfolioRiskData | null;
    error?: FetchError | null;
    onretry: () => void;
    short?: string | null;
  } = $props();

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

  /** 오늘 손익을 보유 중 · 오늘 다 판 종목으로 — 종목별 서버 값(day.gross)의 합. 종목 값이 하나라도 없으면 나누지 않는다. */
  const split = $derived.by(() => {
    if (!d || d.summary.day_gross === null || d.holdings.some((h) => !h.day)) return null;
    let held = 0;
    let sold = 0;
    for (const h of d.holdings) (h.held ? (held += h.day!.gross) : (sold += h.day!.gross));
    return { held: Math.round(held * 100) / 100, sold: Math.round(sold * 100) / 100 };
  });
  /** 섹터 조각 — 무채색 단계(색은 등락에만 쓴다). */
  const sectorArcs = $derived(d ? donutArcs(d.sectors.map((s) => ({ key: s.id, share_bp: s.weight_bp }))) : []);
  const shade = (i: number) => `color-mix(in srgb, var(--ink) ${Math.max(18, 92 - i * 14)}%, transparent)`;
  const sectorIndex = $derived(new Map((d?.sectors ?? []).map((s, i) => [s.id, i])));
  /** 상관 격자 머리 = 보유 종목 이름(코드는 툴팁) — 서버 `codes` 는 보유 행의 symbol 이다. 이름이 없으면 코드 그대로. */
  const corrNames = $derived(
    new Map<string, string>((d?.holdings ?? []).flatMap((h): [string, string][] => (h.held && h.symbol && h.name ? [[h.symbol, h.name]] : []))),
  );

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
  /** 기준 지수 오늘 한 칸 — 기준 종목 오늘 % 와 스윕 상태(서버 값). 보유 · 주문 표의 지수 대비 · 섹터 대비가 이 값을 기준으로 한다. */
  function strengthHead(x: PortfolioRiskData): { text: string; tip: string } {
    const st = x.strength;
    const bench = x.benchmark.instrument_id ?? sourceText(st.benchmark_source, '기준 종목');
    const at = st.sweep_as_of ? ` · ${kstHm(st.sweep_as_of)}` : '';
    const tips = [x.rules.strength];
    if (st.benchmark_today_pct === null) tips.unshift(st.benchmark_today_pct_blank_reason ?? NO_REASON);
    else if (st.benchmark_at) tips.unshift(`${sourceText(st.benchmark_source, bench)} · ${kstHm(st.benchmark_at)} 수신`);
    if (st.sweep_status_reason) tips.unshift(st.sweep_status_reason);
    return { text: `${bench} · 스윕 ${SWEEP_WORD[st.sweep_status]}${at}`, tip: tips.join('\n') };
  }
  /** 상관 칸의 짙기 = |r|(부호는 숫자로만). */
  const cellBg = (r: number | null) => (r === null ? 'transparent' : `color-mix(in srgb, var(--ink) ${Math.round(Math.abs(r) * 38)}%, transparent)`);
</script>

<Section
  dense
  id="pf-risk"
  title="포트 위험 · 섹터 · 베타 · 상관"
  meta={d?.summary.day_sessions ? { tone: 'muted', text: `오늘 = ${d.summary.day_sessions.session} · 기준 ${d.summary.day_sessions.base_session} 종가`, tip: d.rules.day } : null}
>
  {#if error && !d}
    <ErrorState {error} pending={false} {onretry} />
  {:else if !d}
    <SkLines lines={4} />
  {:else if d.account_id === null}
    <Absent what="포트 위험" reason={d.account_blank_reason} {short} />
  {:else}
    {@const s = d.summary}
    {@const head = strengthHead(d)}
    <dl class="sum">
      <div>
        <dt use:tip={d.rules.day}>오늘 손익</dt>
        {#if s.day_gross !== null}
          <dd class="tnum dir-{dir(s.day_gross)}">{signed(s.day_gross)}{unit}</dd>
          <dd class="sub tnum">수수료·세금 {s.day_fees !== null ? money(s.day_fees) : '—'} · 순 {s.day_net !== null ? signed(s.day_net) : '—'}</dd>
          {#if split}
            <dd class="sub tnum" use:tip={'종목별 오늘 손익(서버 값)을 보유 중 · 오늘 다 판 종목으로 나눈 합 — 두 합 = 오늘 손익'}>보유 중 <span class="dir-{dir(split.held)}">{signed(split.held)}</span> · 오늘 판 종목 <span class="dir-{dir(split.sold)}">{signed(split.sold)}</span></dd>
          {/if}
        {:else}
          <dd class="why">{s.day_gross_blank_reason ?? '—'}</dd>
        {/if}
      </div>
      <div>
        <dt use:tip={head.tip}>기준 지수 오늘</dt>
        <dd class="tnum dir-{dir(d.strength.benchmark_today_pct)}">{d.strength.benchmark_today_pct !== null ? pct(d.strength.benchmark_today_pct) : '—'}</dd>
        <dd class="sub">{head.text}</dd>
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

      {#if d.excluded.length || d.holdings.some((h) => !h.held)}
        <div class="centre">
          <ul class="excl">
            {#if d.holdings.some((h) => !h.held)}
              <li class="head">오늘 다 판 종목(실현)</li>
              {#each d.holdings as h (h.instrument_id)}
                {#if !h.held}<li><span class="mono">{h.symbol ?? h.instrument_id}</span> {#if h.day}<span class="tnum dir-{dir(h.day.gross)}">{signed(h.day.gross)}{unit}</span>{:else if h.day_blank_reason}{h.day_blank_reason}{/if}</li>{/if}
              {/each}
            {/if}
            {#each d.excluded as e (e.instrument_id)}<li use:tip={e.reason}><span class="mono">{e.symbol ?? e.instrument_id}</span> 계산에서 빠짐</li>{/each}
          </ul>
        </div>
      {/if}

      {#if d.correlation.codes.length > 1}
        {@const c = d.correlation}
        <div class="right">
          <h3 use:tip={d.rules.correlation}>보유끼리 상관(일간 수익률 · 최근 {c.window}세션)</h3>
          <div class="tbl-wrap">
            <table class="corr" aria-label="보유끼리 상관 격자">
              <thead><tr><th></th>{#each c.codes as code (code)}<th use:tip={code}>{corrNames.get(code) ?? code}</th>{/each}</tr></thead>
              <tbody>
                {#each c.matrix as row, i (c.codes[i])}
                  <tr>
                    <th use:tip={c.codes[i]}>{corrNames.get(c.codes[i]) ?? c.codes[i]}</th>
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
  .sum .sub .dir-up,
  .excl .dir-up {
    color: var(--up);
  }

  .sum dd.dir-down,
  .sum .sub .dir-down,
  .excl .dir-down {
    color: var(--down);
  }

  /* 왼쪽 도넛 | 가운데 다 판 · 빠진 종목 | 오른쪽 상관 격자 — 좁으면 아래로 내려 쌓인다. */
  .board {
    display: flex;
    flex-wrap: wrap;
    gap: 16px 28px;
    align-items: flex-start;
  }

  .centre {
    flex: 1 1 260px;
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

  .excl {
    margin: 8px 0 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .excl .head {
    color: var(--ink2);
    font-weight: 600;
  }

  h3 {
    margin: 16px 0 6px;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink2);
  }

  .right h3 {
    margin-top: 0;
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
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* 열 머리는 짧게(이름 전체는 툴팁) — 칸 폭은 값 칸(44px)이 정한다. */
  .corr thead th {
    max-width: 5.5em;
  }

  .corr tbody th {
    max-width: 8em;
    text-align: left;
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

  .note {
    margin: 6px 0 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .dim {
    color: var(--ink3);
  }
</style>
