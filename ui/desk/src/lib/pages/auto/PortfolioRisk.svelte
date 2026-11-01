<script lang="ts">
  /**
   * 포트 위험 — DESK-1018 §3.3 C3, 원천 `ui.portfolio_risk.v1`(요청 때 읽음, 시장 하나 — 읽기는 PortfolioTab 이 한 번 하고 같은 답을
   * 보유 목록 · 오른쪽 상세 · 섹터 · 보유 · 이 구획이 나눠 쓴다). 기준 지수 오늘 · 포트 베타 · 베타 조정 노출과 계산에서 빠진 종목. 계산은 전부
   * 서버 몫이고 규칙 문장(`rules`)은 툴팁으로 — 화면은 위험 등급 · 점수를 만들지 않는다. 값이 없으면 서버 사유.
   * 섹터 노출은 섹터 · 보유 한 곳(SectorSeats — 같은 사실을 두 번 보이지 않는다), 종목별 칸은 오른쪽 상세, 보유끼리 상관은 지웠다(정민님
   * DESK-1101 §5-5).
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
  const dir = (v: number | null) => (v === null ? null : v > 0 ? 'up' : v < 0 ? 'down' : 'flat');
  const fixed = (v: number, n: number) => (v < 0 ? `−${Math.abs(v).toFixed(n)}` : v.toFixed(n));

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
  /** 기준 지수 오늘 한 칸 — 기준 종목 오늘 % 와 스윕 상태(서버 값). 보유 목록의 지수 대비 · 섹터 대비가 이 값을 기준으로 한다. */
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
</script>

<Section
  dense
  id="pf-risk"
  title="포트 위험"
  meta={d?.summary.day_sessions ? { tone: 'muted', text: `오늘 = ${d.summary.day_sessions.session} · 기준 ${d.summary.day_sessions.base_session} 종가`, tip: d.rules.day } : null}
>
  {#if error && !d}
    <ErrorState {error} pending={false} {onretry} />
  {:else if !d}
    <SkLines lines={3} />
  {:else if d.account_id === null}
    <Absent what="포트 위험" reason={d.account_blank_reason} {short} />
  {:else}
    {@const s = d.summary}
    {@const head = strengthHead(d)}
    <dl class="sum">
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
    </dl>
    {#if d.excluded.length}
      <ul class="excl">
        {#each d.excluded as e (e.instrument_id)}<li use:tip={e.reason}><span class="mono">{e.symbol ?? e.instrument_id}</span> 계산에서 빠짐</li>{/each}
      </ul>
    {/if}
  {/if}
</Section>

<style>
  .sum {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0;
    margin: 0;
  }

  .sum div {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: baseline;
    gap: 2px 12px;
    padding: 8px 0;
    border-bottom: 1px solid var(--line);
  }

  .sum dt {
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .sum dd {
    margin: 0;
    font-size: var(--fs-15);
    color: var(--ink);
    text-align: right;
  }

  .sum dd.sub,
  .sum dd.why {
    grid-column: 1 / -1;
    font-size: var(--fs-12);
    color: var(--ink3);
    text-align: left;
    overflow-wrap: anywhere;
  }

  /* 한국 관례: 상승 빨강 · 하락 파랑. */
  .sum dd.dir-up {
    color: var(--up);
  }

  .sum dd.dir-down {
    color: var(--down);
  }

  .excl {
    margin: 8px 0 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .mono {
    font-family: var(--f-mono);
  }

  @media (max-width: 760px) {
    .sum dt {
      font-size: var(--fs-15);
    }

    .sum dd.sub,
    .sum dd.why,
    .excl {
      font-size: var(--fs-13);
    }
  }
</style>
