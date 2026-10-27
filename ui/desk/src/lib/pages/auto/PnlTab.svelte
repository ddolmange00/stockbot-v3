<script lang="ts">
  /**
   * 자동매매 · 수익(정민님 2026-10-27 "날짜별 pnl 보는 탭 … 일별 pnl 월별 pnl … 누적으로 보면서 성장을 한눈에 볼 수 있는 차트 … 일 주 월
   * 단위로 나눠서 볼 수 있는 차트는 하나로 두고 버튼 누르면 보여주는축을 바꿔주는거지" → 시안 V2 "둘다 브이 투로 가자"): 개설 이후 손익 큰 숫자 ·
   * [일 | 주 | 월] 한 차트 · 오늘 · 이번 주 · 이번 달 · 달력(그날 총평가 변화) · 월별(실현 · 평가 변화 · 수수료) · 날짜별.
   * 값은 모두 서버 `ui.runtime_pnl.v1`(요청 때 읽음) — 화면은 단위 글자와 좌표만. 기록 없는 날은 빈 점 · 점선 칸으로 그리고 사유를 단다
   * (0 이 아니다). 모의 = 증권사 마감 잔고 기록 기준(개설 금액부터), 실계좌 = 토스 표본(입출금이 섞임 — 서버 `flows_unknown`).
   * 레퍼런스: 토스증권 수익 분석(월 수익 내역) · 바이낸스 손익 분석(일별 막대 ↔ 달력 · 누적) · Weezpr(기간 칩 + 누적 선 + 달력).
   */
  import { desk, requestRuntime } from '../../data/client.svelte';
  import type { FetchError } from '../../data/protocol';
  import type { RuntimeMarket } from '../../data/runtime';
  import { calendarWeeks, curvePoints, decimal, monthsOf, PNL_SCALES, type PnlEnvelope, type PnlPeriod, type PnlScale } from '../../data/runtimePnl';
  import { PORTFOLIO_ACCOUNTS, type PortfolioAccount } from '../../nav';
  import { router } from '../../router.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import LoadingNote from '../../widgets/state/LoadingNote.svelte';
  import { decimalDirection, decimalText } from './view';

  let { market }: { market: RuntimeMarket } = $props();

  function readAccount(): PortfolioAccount {
    const a = typeof location === 'undefined' ? null : new URLSearchParams(location.search).get('a');
    return a === 'toss' ? a : 'paper';
  }
  let account = $state<PortfolioAccount>(readAccount());
  $effect(() => {
    void router.route;
    account = readAccount();
  });
  function pickAccount(a: PortfolioAccount) {
    account = a;
    const params = new URLSearchParams(location.search);
    if (a === 'paper') params.delete('a');
    else params.set('a', a);
    const qs = params.toString();
    history.replaceState(history.state, '', `${location.pathname}${qs ? `?${qs}` : ''}`);
  }

  let env = $state.raw<PnlEnvelope | null>(null);
  let error = $state<FetchError | null>(null);
  let loading = $state(false);
  let seq = 0;
  // 다시 읽는 계기 = 시장 · 계좌 · 그 시장 계좌 주제의 새 스냅샷(체결 · 잔고가 바뀌면 바뀐다).
  const accountTopic = $derived(market === 'KR' ? desk.runtimeAccountKr : desk.runtimeAccountUs);
  const trigger = $derived(`${market}|${account}|${accountTopic.env?.snapshot_id ?? ''}`);
  function load() {
    const mine = ++seq;
    loading = true;
    void requestRuntime({ kind: 'pnl', market, account: account === 'toss' ? 'toss' : 'paper' }).then((outcome) => {
      if (mine !== seq) return;
      loading = false;
      if (outcome.kind === 'error') {
        error = outcome.error;
        return;
      }
      error = null;
      if (outcome.env.schema === 'ui.runtime_pnl.v1') env = outcome.env;
    });
  }
  $effect(() => {
    void trigger;
    load();
  });

  const d = $derived(env && env.data.market === market ? env.data : null);
  let scale = $state<PnlScale>('day');
  const SCALE_LABEL: Record<PnlScale, string> = { day: '일', week: '주', month: '월' };

  const krw = $derived(d?.currency === 'KRW');
  /** 금액 글자(부호 · 단위) — 값은 서버 문자열 그대로. */
  const money = (v: string | null, signed = false) => {
    if (v === null) return '—';
    const t = decimalText(v);
    const s = signed && !t.startsWith('−') && /[1-9]/.test(v) ? `+${t}` : t;
    return krw ? `${s}원` : `${s} ${d?.currency ?? ''}`.trimEnd();
  };
  const pctText = (v: string | null) => (v === null ? null : `${v.startsWith('-') ? '−' : /[1-9]/.test(v) ? '+' : ''}${decimalText(v.replace(/^-/, ''))}%`);
  const dir = (v: string | null) => decimalDirection(v);
  /** 달력 칸 금액 — 원화는 만 단위로 짧게(글자만). */
  const short = (v: string | null) => {
    const x = decimal(v);
    if (x === null) return '';
    const sign = x > 0 ? '+' : x < 0 ? '−' : '';
    const a = Math.abs(x);
    if (!krw) return `${sign}${a.toFixed(a >= 100 ? 0 : 2)}`;
    return a >= 10_000 ? `${sign}${(a / 10_000).toFixed(a >= 1_000_000 ? 0 : 1)}만` : `${sign}${a.toLocaleString('ko-KR')}`;
  };

  const since = $derived(d?.periods.since_opening ?? null);
  const pts = $derived(d ? curvePoints(d, scale) : []);

  // 차트 좌표(서버 점 그대로 — 빈 점은 선을 끊고 점선으로 잇는다).
  const W = 360;
  const H = 180;
  const PAD = { l: 8, r: 8, t: 22, b: 22 };
  const geo = $derived.by(() => {
    const vals = pts.map((p) => p.value).filter((v): v is number => v !== null);
    if (vals.length === 0) return null;
    let lo = Math.min(...vals);
    let hi = Math.max(...vals);
    if (hi === lo) {
      hi += Math.abs(hi) * 0.001 || 1;
      lo -= Math.abs(lo) * 0.001 || 1;
    }
    const n = Math.max(pts.length - 1, 1);
    const x = (i: number) => PAD.l + ((W - PAD.l - PAD.r) * i) / n;
    const y = (v: number) => PAD.t + ((H - PAD.t - PAD.b) * (hi - v)) / (hi - lo);
    const known = pts.map((p, i) => (p.value === null ? null : { x: x(i), y: y(p.value), p }));
    const solid: string[] = [];
    const gaps: string[] = [];
    let prev: { x: number; y: number } | null = null;
    let broke = false;
    for (const k of known) {
      if (!k) {
        if (prev) broke = true;
        continue;
      }
      if (prev) (broke ? gaps : solid).push(`M${prev.x.toFixed(1)} ${prev.y.toFixed(1)}L${k.x.toFixed(1)} ${k.y.toFixed(1)}`);
      prev = k;
      broke = false;
    }
    const base = pts[0]?.value ?? null;
    return { known, solid: solid.join(''), gaps: gaps.join(''), baseY: base === null ? null : y(base), first: pts[0]?.label ?? '', last: pts.at(-1)?.label ?? '' };
  });
  const lastTone = $derived.by(() => {
    const first = pts.find((p) => p.value !== null)?.value ?? null;
    const last = [...pts].reverse().find((p) => p.value !== null)?.value ?? null;
    return first === null || last === null || last === first ? 'flat' : last > first ? 'up' : 'down';
  });

  // 달력 — 응답 안의 달, 최신 먼저.
  const months = $derived(d ? monthsOf(d) : []);
  let monthIdx = $state(0);
  const ym = $derived(months[Math.min(monthIdx, Math.max(months.length - 1, 0))] ?? null);
  const weeks = $derived(d && ym ? calendarWeeks(d, ym) : []);
  const today = $derived(d?.periods.today.to_session ?? null);

  const strip = $derived.by(() => {
    if (!d) return [];
    const row = (label: string, p: PnlPeriod) => ({ label, p });
    return [row('오늘', d.periods.today), row('이번 주', d.periods.week), row('이번 달', d.periods.month)];
  });
  const firstClause = (s: string | null) => (s ? s.split(' — ')[0] : '');
</script>

<div class="pnl">
  <div class="pick">
    <Segmented label="계좌" options={PORTFOLIO_ACCOUNTS} value={account} onchange={(a: PortfolioAccount) => pickAccount(a)} />
  </div>

  {#if !d}
    {#if error}
      <ErrorState {error} pending={loading} onretry={load} />
    {:else}
      <LoadingNote label="손익" />
    {/if}
  {:else}
    <section class="hero" aria-label="개설 이후 손익">
      <span class="lbl">{d.baseline ? '개설 이후 손익' : '첫 표본 이후 손익'}</span>
      <span class="big tnum dir-{dir(since?.change ?? null)}">{money(since?.change ?? null, true)}</span>
      {#if since?.change_pct}<span class="pct tnum dir-{dir(since.change_pct)}">{pctText(since.change_pct)}</span>{/if}
      {#if since?.change === null && since?.change_blank_reason}<span class="why">{since.change_blank_reason}</span>{/if}
      <span class="sub tnum">
        {since?.from_session ?? ''} 시작 {money(since?.from_total ?? null)} → {since?.to_provisional ? '지금' : (since?.to_session ?? '')} {money(since?.to_total ?? null)}{since?.to_provisional ? ' (진행 중)' : ''}
      </span>
      {#if d.flows_unknown}<span class="why">입출금이 섞인 값 — 토스 계좌는 입출금 기록이 없어 손익과 가르지 못함</span>{/if}
    </section>

    <section class="chart" aria-label="총평가금액 곡선">
      <div class="seg" role="group" aria-label="차트 단위">
        {#each PNL_SCALES as s (s)}
          <button type="button" class="sb press" aria-pressed={scale === s} onclick={() => (scale = s)}>{SCALE_LABEL[s]}</button>
        {/each}
      </div>
      {#if geo}
        <svg viewBox="0 0 {W} {H}" role="img" aria-label="총평가금액 {SCALE_LABEL[scale]} 단위 — {pts.length}점, 기록 없는 점 {pts.filter((p) => p.value === null).length}">
          {#if geo.baseY !== null}<line class="base" x1={PAD.l} x2={W - PAD.r} y1={geo.baseY} y2={geo.baseY} />{/if}
          {#if geo.gaps}<path class="gap" d={geo.gaps} />{/if}
          {#if geo.solid}<path class="ln {lastTone}" d={geo.solid} />{/if}
          {#each geo.known as k, i (i)}
            {#if k}<circle class="pt {lastTone}" class:prov={k.p.provisional} cx={k.x} cy={k.y} r={k.p.provisional ? 4 : 3} />{/if}
          {/each}
          <text class="ax" x={PAD.l} y={H - 4}>{geo.first}</text>
          <text class="ax" x={W - PAD.r} y={H - 4} text-anchor="end">{pts.at(-1)?.provisional ? '지금' : geo.last}</text>
        </svg>
        {#if pts.some((p) => p.value === null)}
          <p class="note" use:tip={pts.filter((p) => p.value === null).map((p) => p.label).join(' · ')}>점선 = 그 사이 마감 기록 없음 {pts.filter((p) => p.value === null).length}{SCALE_LABEL[scale] === '일' ? '일' : '점'} · 빈 점 = 오늘(진행 중)</p>
        {/if}
      {:else}
        <p class="why">곡선에 그릴 점이 아직 없음</p>
      {/if}
      <p class="note">{d.basis_text ?? d.basis}</p>
    </section>

    <section class="stats" aria-label="기간 손익">
      {#each strip as x (x.label)}
        <div class="st">
          <span class="sl">{x.label}</span>
          {#if x.p.change !== null}
            <span class="sv tnum dir-{dir(x.p.change)}">{money(x.p.change, true)}</span>
            <span class="sp tnum dir-{dir(x.p.change_pct)}">{pctText(x.p.change_pct) ?? ''}</span>
          {:else}
            <span class="sw" use:tip={x.p.change_blank_reason}>{firstClause(x.p.change_blank_reason) || '값 없음'}</span>
          {/if}
        </div>
      {/each}
    </section>

    {#if ym}
      <section class="cal" aria-label="손익 달력">
        <div class="ch">
          <h3>달력</h3>
          <div class="mn">
            <button type="button" class="nv press" aria-label="이전 달" disabled={monthIdx >= months.length - 1} onclick={() => monthIdx++}>‹</button>
            <span class="tnum">{ym.replace('-', '년 ')}월</span>
            <button type="button" class="nv press" aria-label="다음 달" disabled={monthIdx === 0} onclick={() => monthIdx--}>›</button>
          </div>
        </div>
        <div class="grid" role="grid">
          {#each ['월', '화', '수', '목', '금', '토', '일'] as w (w)}<span class="wd">{w}</span>{/each}
          {#each weeks as week, wi (wi)}
            {#each week as c, ci (ci)}
              {#if !c}
                <span class="c off"></span>
              {:else if !c.day}
                <span class="c off">{Number(c.date.slice(8))}</span>
              {:else}
                {@const v = c.day.change}
                <span
                  class="c tnum"
                  class:nod={v === null}
                  class:up={dir(v) === 'up'}
                  class:down={dir(v) === 'down'}
                  class:now={c.date === today}
                  use:tip={v === null ? (c.day.change_blank_reason ?? c.day.close_total_blank_reason) : `${c.date} · ${money(v, true)}${c.day.change_pct ? ` (${pctText(c.day.change_pct)})` : ''}${c.day.close_total ? ` · 마감 ${money(c.day.close_total)}` : ''}`}
                >
                  {Number(c.date.slice(8))}
                  <i>{v !== null ? short(v) : c.day.close_total !== null ? '첫 기록' : '없음'}</i>
                </span>
              {/if}
            {/each}
          {/each}
        </div>
        <p class="note">칸 = 그날 총평가 변화(앞 거래일 마감 대비, 빨강 이익 · 파랑 손실) · 테두리 = 오늘(진행 중) · 점선 = 그날 마감 기록 없음(칸을 누르면 사유)</p>
      </section>
    {/if}

    <section class="months" aria-label="월별 손익">
      <h3>월별</h3>
      {#each d.months as m (m.month)}
        <div class="mh">
          <div class="ml">
            <span class="mt">{m.month.replace('-', '년 ')}월{m.to_provisional ? ' · 진행 중' : ''}</span>
            <span class="ms">거래일 {m.sessions ?? '—'} · 기록 {m.sessions_with_record ?? '—'}</span>
          </div>
          <div class="mr">
            {#if m.change !== null}
              <span class="mv tnum dir-{dir(m.change)}">{money(m.change, true)}</span>
              <span class="mp tnum dir-{dir(m.pct)}">{pctText(m.pct) ?? ''}</span>
            {:else}
              <span class="sw" use:tip={m.change_blank_reason}>{firstClause(m.change_blank_reason) || '값 없음'}</span>
            {/if}
          </div>
        </div>
        <div class="mrow"><span>실현손익</span><span class="tnum dir-{dir(m.realized)}">{money(m.realized, true)}</span></div>
        <div class="mrow"><span>평가손익 변화</span><span class="tnum dir-{dir(m.unrealized_change)}">{money(m.unrealized_change, true)}</span></div>
        <div class="mrow"><span>수수료 · 세금</span><span class="tnum" use:tip={m.fees_blank_reason}>{m.fees !== null ? money(m.fees) : firstClause(m.fees_blank_reason) || '—'}</span></div>
      {/each}
    </section>

    <section class="days" aria-label="날짜별 손익">
      <h3>날짜별</h3>
      {#each [...d.days].reverse().slice(0, 30) as x (x.session)}
        <div class="dr">
          <div class="dl">
            <span class="dt tnum">{x.session.slice(5).replace('-', '.')}{x.provisional ? ' · 진행 중' : ''}</span>
            <span class="ds tnum">{x.close_total !== null ? `총평가 ${money(x.close_total)}` : firstClause(x.close_total_blank_reason) || '마감 기록 없음'}</span>
          </div>
          <span class="dv tnum dir-{dir(x.change)}" use:tip={x.change === null ? x.change_blank_reason : null}>{x.change !== null ? money(x.change, true) : x.close_total !== null ? '첫 기록' : ''}</span>
        </div>
      {/each}
    </section>
  {/if}
</div>

<style>
  /* 한 열 — 넓은 화면에서도 읽는 폭(차트 · 달력이 늘어지지 않게). */
  .pnl {
    display: grid;
    gap: var(--sp-24);
    min-width: 0;
    max-width: 720px;
  }

  .pick {
    display: flex;
    align-items: center;
    gap: var(--sp-16);
  }

  .hero {
    display: grid;
    gap: 4px;
  }

  .lbl {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .big {
    font-size: 32px;
    font-weight: 700;
    line-height: 1.2;
    color: var(--ink);
  }

  .pct {
    font-size: var(--fs-15);
    font-weight: 600;
  }

  .sub,
  .note {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .why,
  .sw {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  .chart {
    display: grid;
    gap: 8px;
  }

  .seg {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    padding: 3px;
    border-radius: var(--r-ctl, 8px);
    background: var(--s2);
  }

  .sb {
    min-height: 36px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--ink2);
    font: inherit;
    font-size: var(--fs-14, 14px);
    cursor: pointer;
  }

  .sb[aria-pressed='true'] {
    background: var(--bg);
    color: var(--ink);
    font-weight: 600;
    box-shadow: 0 1px 2px rgb(0 0 0 / 0.08);
  }

  svg {
    width: 100%;
    height: auto;
    max-height: 240px;
  }

  .base {
    stroke: var(--line2);
    stroke-dasharray: 3 4;
  }

  .gap {
    fill: none;
    stroke: var(--line2);
    stroke-width: 1.5;
    stroke-dasharray: 2 5;
  }

  .ln {
    fill: none;
    stroke: var(--ink2);
    stroke-width: 2;
  }

  .ln.up,
  .pt.up {
    stroke: var(--up);
  }

  .ln.down,
  .pt.down {
    stroke: var(--down);
  }

  .pt {
    fill: var(--ink2);
    stroke: var(--ink2);
  }

  .pt.up {
    fill: var(--up);
  }

  .pt.down {
    fill: var(--down);
  }

  .pt.prov {
    fill: var(--bg);
    stroke-width: 2;
  }

  .ax {
    font-size: 11px;
    fill: var(--ink3);
  }

  .stats {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    border-block: 1px solid var(--line);
  }

  .st {
    display: grid;
    align-content: start;
    gap: 3px;
    padding: 10px 0;
  }

  .st + .st {
    padding-left: 12px;
    border-left: 1px solid var(--line);
  }

  .sl {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .sv {
    font-size: var(--fs-15);
    font-weight: 600;
  }

  .sp {
    font-size: var(--fs-12);
  }

  h3 {
    margin: 0;
    font-size: var(--fs-16, 16px);
    font-weight: 700;
    color: var(--ink);
  }

  .ch {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-bottom: 8px;
  }

  .mn {
    display: flex;
    align-items: center;
    gap: 4px;
    font-size: var(--fs-15);
    font-weight: 600;
  }

  .nv {
    min-width: 44px;
    min-height: 44px;
    border: 0;
    background: none;
    color: var(--ink2);
    font-size: 20px;
    cursor: pointer;
  }

  .nv:disabled {
    color: var(--line2);
    cursor: default;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
    gap: 4px;
  }

  .wd {
    padding: 4px 0;
    text-align: center;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .c {
    display: grid;
    justify-items: center;
    align-content: start;
    gap: 1px;
    min-height: 48px;
    padding-top: 6px;
    border-radius: 8px;
    font-size: var(--fs-13);
    color: var(--ink);
    background: var(--s1);
  }

  .c i {
    font-style: normal;
    font-size: 11px;
    color: var(--ink3);
  }

  .c.off {
    background: none;
    color: var(--ink3);
    opacity: 0.6;
  }

  .c.nod {
    background: none;
    border: 1px dashed var(--line2);
  }

  .c.up {
    background: color-mix(in oklch, var(--up) 12%, var(--bg));
  }

  .c.up i {
    color: var(--up);
  }

  .c.down {
    background: color-mix(in oklch, var(--down) 12%, var(--bg));
  }

  .c.down i {
    color: var(--down);
  }

  .c.now {
    outline: 1.5px solid var(--ink2);
  }

  .cal .note {
    margin-top: 8px;
  }

  .months,
  .days {
    display: grid;
  }

  .mh,
  .dr {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    min-height: 56px;
    border-bottom: 1px solid var(--line);
  }

  .ml,
  .dl {
    display: grid;
    gap: 2px;
    min-width: 0;
  }

  .mt,
  .dt {
    font-size: var(--fs-16, 16px);
    font-weight: 600;
    color: var(--ink);
  }

  .ms,
  .ds {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .mr {
    display: grid;
    justify-items: end;
    gap: 2px;
  }

  .mv,
  .dv {
    font-size: var(--fs-16, 16px);
    font-weight: 600;
  }

  .mp {
    font-size: var(--fs-12);
  }

  .mrow {
    display: flex;
    justify-content: space-between;
    min-height: 40px;
    align-items: center;
    padding-left: 12px;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-14, 14px);
    color: var(--ink2);
  }
</style>
