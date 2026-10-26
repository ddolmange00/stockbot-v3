<script lang="ts">
  /**
   * 수급 N거래일(종합 오른쪽, 2026-10-07 대표님 "오늘 하루만 볼 게 아니라 며칠 기록") — 서버 `flow.investor_daily` 행(정본
   * investor_flows 를 분석이 담은 것) 그대로. 외국인·기관·개인 순매수 금액을 거래일마다 위(매수)·아래(매도) 막대로, 맨 오른쪽이 최근.
   * 막대 높이는 이 칸 안의 가장 큰 절댓값 기준(같은 화면 비교용 그림, 판정 아님). 연속 일수·5·20세션 합·창 안 위치는 서버
   * `investor_daily.stats`(정본 investor_flows, 사실 통계) 그대로 — 화면은 더하지 않는다. 값이 없는 날(null)은 빈칸, 0 으로 그리지 않는다.
   */
  import type { InvestorDaily } from '../../data/instrument';

  /** `href` = 일별 표 자리(같은 절 안에 접혀 있으면 주지 않는다 — 2026-10-14 수급·시장 절). */
  let { daily, blank = null, href = null }: { daily: InvestorDaily | null; blank?: string | null; href?: string | null } = $props();

  const DAYS = 20;
  const WHO = [
    { key: 'foreign_net_value', label: '외국인' },
    { key: 'institution_net_value', label: '기관' },
    { key: 'individual_net_value', label: '개인' },
  ] as const;

  const rows = $derived((daily?.rows ?? []).filter((r) => r.date).sort((a, b) => (a.date! < b.date! ? -1 : 1)).slice(-DAYS));
  const unit = $derived(daily?.value_unit === 'KRW' ? 1e8 : 1);
  const unitText = $derived(daily?.value_unit === 'KRW' ? '억원' : (daily?.value_unit ?? ''));
  const fmt = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 0 });
  const signed = (v: number | null) => (v === null ? '—' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${fmt.format(Math.abs(v / unit))}`);
  const lines = $derived(
    WHO.map((w) => {
      const vals = rows.map((r) => r[w.key] as number | null);
      const m = Math.max(1, ...vals.map((v) => Math.abs(v ?? 0)));
      return { ...w, vals, m, last: vals.at(-1) ?? null };
    }),
  );
  const lastDate = $derived(rows.at(-1)?.date ?? null);
  const stats = $derived(daily?.stats ?? null);
  const STAT_KEY: Record<string, string> = { foreign_net_value: 'foreign', institution_net_value: 'institution', individual_net_value: 'individual' };
  const END: Record<string, string> = { SIGN: '', NO_TRADE: ' · 거래 없는 날에서 끊김', UNKNOWN: ' · 모르는 날에서 끊김', WINDOW: ' · 창 끝까지' };
  function streakText(s: { streak_days: number; streak_side: 'BUY' | 'SELL' | null; streak_end: string }): string {
    if (!s.streak_side || s.streak_days === 0) return '연속 없음';
    return `${s.streak_side === 'BUY' ? '매수' : '매도'} ${s.streak_days}일째${END[s.streak_end] ?? ''}`;
  }
  const short = (d: string | null) => (d ? d.slice(5).replace('-', '.') : '');
</script>

{#if rows.length}
  <div class="fd">
    <p class="head"><span>{short(rows[0].date)} – {short(lastDate)} · {rows.length}거래일</span><span>{unitText}</span></p>
    {#each lines as l (l.key)}
      <div class="ln">
        <span class="who">{l.label}</span>
        <span class="bars" role="img" aria-label="{l.label} 순매수 {rows.length}거래일">
          {#each l.vals as v, i (i)}
            <span class="col" title="{rows[i].date} {l.label} {signed(v)}{unitText}">
              {#if v !== null}<i class:up={v > 0} class:down={v < 0} style:height="{Math.max(1, (Math.abs(v) / l.m) * 50)}%"></i>{/if}
            </span>
          {/each}
        </span>
        <b class="last tnum" class:up={(l.last ?? 0) > 0} class:down={(l.last ?? 0) < 0}>{signed(l.last)}</b>
      </div>
      {@const st = stats?.groups[STAT_KEY[l.key]] ?? null}
      {#if st}
        <p class="st tnum">
          <span class:up={st.streak_side === 'BUY'} class:down={st.streak_side === 'SELL'}>{streakText(st)}</span>
          <span>5세션 <b class:up={(st.sum_5 ?? 0) > 0} class:down={(st.sum_5 ?? 0) < 0}>{signed(st.sum_5)}</b></span>
          <span>20세션 <b class:up={(st.sum_20 ?? 0) > 0} class:down={(st.sum_20 ?? 0) < 0}>{signed(st.sum_20)}</b></span>
          <span title={st.pctile === null ? (st.pctile_blank_reason ?? '') : `최근 ${stats?.window_sessions ?? '—'}세션 중 거래한 ${st.pctile_n}세션 기준`}>위치 {st.pctile === null ? '—' : `${st.pctile.toFixed(0)}%`}</span>
        </p>
      {/if}
    {/each}
    {#if stats}<p class="foot">위치 = 최근 {stats.window_sessions}세션 순매수 중 백분위{#if href} · <a {href}>일별 표 →</a>{/if}</p>{/if}
    {#if !stats && href}<p class="foot"><a {href}>일별 표 →</a></p>{/if}
  </div>
{:else}
  <p class="foot">{blank ?? '종목 투자자 수급 없음'}</p>
{/if}

<style>
  .fd {
    display: grid;
    gap: 6px;
  }

  .head {
    display: flex;
    justify-content: space-between;
    margin: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .ln {
    display: grid;
    grid-template-columns: 44px minmax(0, 1fr) 72px;
    align-items: center;
    gap: 8px;
  }

  .who {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .bars {
    display: flex;
    gap: 2px;
    height: 36px;
    background: linear-gradient(var(--line2), var(--line2)) 0 50% / 100% 1px no-repeat;
  }

  .col {
    position: relative;
    flex: 1;
    min-width: 0;
  }

  .col i {
    position: absolute;
    left: 0;
    right: 0;
    border-radius: 1px;
  }

  .col i.up {
    bottom: 50%;
    background: var(--up);
  }

  .col i.down {
    top: 50%;
    background: var(--down);
  }

  .col:hover i {
    opacity: 0.7;
  }

  .last {
    text-align: right;
    font-size: var(--fs-13);
    font-weight: 600;
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  .st {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 12px;
    margin: -2px 0 4px 52px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .st b {
    font-weight: 500;
  }

  .foot {
    margin: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .foot a {
    color: var(--ink2);
  }

  /* 폰: 글자 13px 이상(주체 · 마지막 값 14px). */
  @media (max-width: 760px) {
    .head,
    .st,
    .foot {
      font-size: 13px;
    }

    .who,
    .last {
      font-size: 14px;
    }

    .ln {
      grid-template-columns: 48px minmax(0, 1fr) 76px;
    }

    .st {
      margin-left: 56px;
    }
  }
</style>
