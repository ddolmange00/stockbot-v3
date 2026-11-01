<script lang="ts">
  /**
   * 자동매매 · 수익(정민님 2026-10-27 "날짜별 pnl 보는 탭 … 일별 pnl 월별 pnl … 누적으로 보면서 성장을 한눈에 볼 수 있는 차트 … 일 주 월
   * 단위로 나눠서 볼 수 있는 차트는 하나로 두고 버튼 누르면 보여주는축을 바꿔주는거지" → 시안 V2 "둘다 브이 투로 가자"): 개설 이후 손익 큰 숫자 ·
   * [일 | 주 | 월] 한 차트 · 판매수익(10-29 토스 판매수익 그대로 — 달 · 그달 합계 · [일별 | 종목별 합계], `SalesProfit`).
   * 값은 모두 서버 `ui.runtime_pnl.v1`(요청 때 읽음) — 화면은 단위 글자와 좌표만. 기록 없는 날은 빈 점 · 점선 칸으로 그리고 사유를 단다
   * (0 이 아니다). 모의 = 증권사 마감 잔고 기록 기준(개설 금액부터), 실계좌 = 토스 표본(입출금이 섞임 — 서버 `flows_unknown`).
   * 레퍼런스: 토스증권 수익 분석(월 수익 내역) · 바이낸스 손익 분석(일별 막대 ↔ 달력 · 누적) · Weezpr(기간 칩 + 누적 선 + 달력).
   * 복원한 마감(증권사 체결 내역과 그날 종가 — 서버 `close_basis` RESTORED_FROM_BROKER_FILLS)은 곡선의 네모 점으로 가른다.
   */
  import { desk, requestRuntime } from '../../data/client.svelte';
  import type { FetchError } from '../../data/protocol';
  import type { RuntimeMarket } from '../../data/runtime';
  import { curvePoints, PNL_SCALES, type PnlEnvelope, type PnlScale } from '../../data/runtimePnl';
  import { PORTFOLIO_ACCOUNTS, type PortfolioAccount } from '../../nav';
  import { router } from '../../router.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import LoadingNote from '../../widgets/state/LoadingNote.svelte';
  import AiGateOutcome from './AiGateOutcome.svelte';
  import SalesProfit from './SalesProfit.svelte';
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
  const since = $derived(d?.periods.since_opening ?? null);
  /**
   * 첫 줄 = 그 시장 계좌 주제의 계좌 손익 묶음(서버 `pnl`, 10-28 — 띠 · 포트폴리오 · 체결 기록 · 지휘소와 같은 값, 같은 시각): 큰 숫자 =
   * 총손익(누적 실현 + 수수료 뺀 평가손익, 정민님 "현재까지 총 손익금액 실시간"), 그 아래 누적 실현 · 수수료 뺀 평가손익 · 오늘 실현, 대조 줄
   * = 총평가 변동. 모의 계좌에만 있다 — 토스 · 옛 서버는 이 응답의 기간 값.
   */
  const block = $derived(account === 'paper' ? (accountTopic.env?.data.pnl ?? null) : null);
  const hero = $derived(
    account === 'paper'
      ? block?.total_pnl
        ? { label: block.total_pnl.label, change: block.total_pnl.amount, pct: block.total_pnl.pct, why: block.total_pnl.blank_reason }
        : { label: '총손익', change: null, pct: null, why: accountTopic.env?.data.pnl_blank_reason ?? '계좌 손익 묶음 받는 중' }
      : { label: null, change: since?.change ?? null, pct: since?.change_pct ?? null, why: since?.change_blank_reason ?? null },
  );
  const pts = $derived(d ? curvePoints(d, scale) : []);

  // 차트 좌표(서버 점 그대로 — 빈 점은 선을 끊고 점선으로 잇는다). 폭 = 차트 구획의 실제 폭(PC 에서 가운데 480px 로
  // 줄어 양옆이 비던 것 — 정민님 10-28 "오른쪽 텅텅"), 폰 폭 이하는 360 × 180 그대로.
  let chartW = $state(360);
  const W = $derived(Math.max(360, Math.round(chartW)));
  const H = $derived(W > 600 ? 240 : 180);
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

  const firstClause = (s: string | null) => (s ? s.split(' — ')[0] : '');

  const restoredPts = $derived(pts.filter((p) => p.restored).length);
  const chartLegend = $derived.by(() => {
    const gaps = pts.filter((p) => p.value === null).length;
    return [
      gaps ? `점선 = 마감 기록 없는 구간 ${gaps}${scale === 'day' ? '일' : '점'}` : null,
      pts.at(-1)?.provisional ? '빈 점 = 오늘(진행 중)' : null,
      restoredPts ? `네모 점 = 복원한 마감${scale === 'day' ? ` ${restoredPts}일` : ''}` : null,
    ].filter((x): x is string => x !== null);
  });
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
      <span class="lbl">{hero.label ?? (d.baseline ? '개설 이후 손익' : '첫 표본 이후 손익')}</span>
      <span class="big tnum dir-{dir(hero.change)}">{money(hero.change, true)}</span>
      {#if hero.pct}<span class="pct tnum dir-{dir(hero.pct)}">{pctText(hero.pct)}</span>{/if}
      {#if hero.change === null && hero.why}<span class="why">{hero.why}</span>{/if}
      {#if block}
        <span class="sub tnum">
          {#each [block.realized_since_opening, block.unrealized_after_fees, block.realized_today] as f (f.label)}
            <span class="bf" use:tip={f.amount === null ? f.blank_reason : null}>{f.label} <span class="dir-{dir(f.amount)}">{f.amount === null ? '—' : money(f.amount, true)}</span></span>
          {/each}
        </span>
        <span class="sub tnum">
          {block.since_opening.label} {money(block.since_opening.amount, true)} · {block.since_opening.base_label} {money(block.since_opening.base)} → 총평가 {money(block.total_eval.amount)}{#if block.total_eval.provisional}<span class="prov" use:tip={block.total_eval.provisional_reason}> · 정산 전 잠정</span>{/if}
        </span>
      {:else if account !== 'paper'}
        <span class="sub tnum">
          {since?.from_session ?? ''} 시작 {money(since?.from_total ?? null)} → {since?.to_provisional ? '지금' : (since?.to_session ?? '')} {money(since?.to_total ?? null)}{since?.to_provisional ? ' (진행 중)' : ''}{#if since?.to_provisional_reason}<span class="prov" use:tip={since.to_provisional_reason}> · 정산 전 잠정</span>{/if}
        </span>
      {/if}
      {#if d.flows_unknown}<span class="why">입출금이 섞인 값 — 토스 계좌는 입출금 기록이 없어 손익과 가르지 못함</span>{/if}
    </section>

    <section class="chart" aria-label="총평가금액 곡선" bind:clientWidth={chartW}>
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
            {#if k?.p.restored}
              <rect class="pt {lastTone}" x={k.x - 3} y={k.y - 3} width="6" height="6" />
            {:else if k}
              <circle class="pt {lastTone}" class:prov={k.p.provisional} cx={k.x} cy={k.y} r={k.p.provisional ? 4 : 3} />
            {/if}
          {/each}
          <text class="ax" x={PAD.l} y={H - 4}>{geo.first}</text>
          <text class="ax" x={W - PAD.r} y={H - 4} text-anchor="end">{pts.at(-1)?.provisional ? '지금' : geo.last}</text>
        </svg>
        {#if chartLegend.length}
          <p
            class="note"
            use:tip={[
              pts.some((p) => p.value === null) ? `기록 없음: ${pts.filter((p) => p.value === null).map((p) => p.label).join(' · ')}` : null,
              restoredPts ? `복원: ${pts.filter((p) => p.restored).map((p) => p.label).join(' · ')}` : null,
            ]
              .filter(Boolean)
              .join('\n') || null}
          >
            {chartLegend.join(' · ')}
          </p>
        {/if}
      {:else}
        <p class="why">곡선에 그릴 점이 아직 없음</p>
      {/if}
      <p class="note" use:tip={d.basis_text}>{firstClause(d.basis_text) || d.basis}</p>
    </section>

    <div class="salesw">
      <SalesProfit sales={d.sales} why={d.sales_blank_reason} {market} {money} {pctText} />
    </div>
  {/if}
</div>
<AiGateOutcome {market} />

<style>
  /* 폰 · 좁은 화면 = 한 열(읽는 폭 720). */
  .pnl {
    display: grid;
    gap: var(--sp-24);
    min-width: 0;
    max-width: 720px;
  }

  /* PC = 두 열(정민님 10-28 "pc화면 모바일화면은 배치 다르게"): 왼쪽 큰 숫자 · 차트, 오른쪽 판매수익. */
  @media (min-width: 1100px) {
    .pnl {
      max-width: 1600px;
      grid-template-columns: minmax(0, 3fr) minmax(0, 2fr);
      grid-template-areas:
        'pick  pick'
        'hero  sales'
        'chart sales';
      column-gap: 48px;
      align-items: start;
    }

    .pick {
      grid-area: pick;
    }

    .hero {
      grid-area: hero;
    }

    .chart {
      grid-area: chart;
    }

    .salesw {
      grid-area: sales;
    }

    .pnl > :global(.state),
    .pnl > :global(p) {
      grid-column: 1 / -1;
    }

    svg {
      max-height: none;
    }
  }

  .salesw {
    min-width: 0;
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

  .bf + .bf::before {
    content: ' · ';
  }

  .why {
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
</style>
