<script lang="ts">
  /**
   * 자동매매 · 수익 — 시안 B '매매 일지형'(정민님 11-01 "abbabb", DESK-1101 §5-6): 계좌 · 기간 선택 → 계좌 손익 한 줄 → 숫자 여섯(승률 ·
   * 손익비 · 평균 이익 · 평균 손실 · 최대 낙폭 · 실현 합계 — 서버 `trade_stats`) → 계좌 곡선 | 날마다 실현 달력 → 전략 · 셋업별 성과 |
   * 판매수익(10-29 토스 판매수익 그대로, `SalesProfit`) → 두 시장 합산 · 주문 · 체결 기록(포트폴리오에서 옮김, §5-10). AI 최종 선정 성과
   * (P1-9 `AiGateOutcome`)는 페이지 맨 아래 전체 폭.
   * 값은 모두 서버 `ui.runtime_pnl.v1`(요청 때 읽음) — 집계(승률 · 손익비 · 낙폭 · 전략별)는 서버가 내고 화면은 단위 글자와 좌표만.
   * 기록 없는 날은 빈 점 · 빈 칸으로 그리고 사유를 단다(0 이 아니다). 모의 = 증권사 마감 잔고 기록 기준(개설 금액부터), 실계좌 = 토스
   * 표본(입출금이 섞임 — 서버 `flows_unknown`, 매도별 통계 · 낙폭 없음). 폰 = 시안 `pnlPhone`(기간 변동 큰 숫자 + 곡선 → 숫자 여섯 →
   * 묶음 → 판매수익 …, 한 구획 한 화면).
   */
  import { demandTopics, desk, requestRuntime } from '../../data/client.svelte';
  import type { FetchError } from '../../data/protocol';
  import type { RuntimeMarket } from '../../data/runtime';
  import { PNL_PERIODS, type PnlEnvelope, type PnlPeriodId } from '../../data/runtimePnl';
  import { PORTFOLIO_ACCOUNTS, type PortfolioAccount } from '../../nav';
  import { router } from '../../router.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import PhoneHead from '../../widgets/PhoneHead.svelte';
  import PhoneStats, { type Stat } from '../../widgets/PhoneStats.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import LoadingNote from '../../widgets/state/LoadingNote.svelte';
  import AiGateOutcome from './AiGateOutcome.svelte';
  import CombinedNav from './CombinedNav.svelte';
  import PnlCalendar from './PnlCalendar.svelte';
  import PnlCurve from './PnlCurve.svelte';
  import PnlCurveHead from './PnlCurveHead.svelte';
  import PnlGroups from './PnlGroups.svelte';
  import PnlLedger from './PnlLedger.svelte';
  import { PERIOD_OPTIONS, headOf, kpiCells, moneyOf, pctOf, pickHead, toneOf, type CurvePick } from './pnlView';
  import SalesProfit from './SalesProfit.svelte';
  import Section from './Section.svelte';

  let { market }: { market: RuntimeMarket } = $props();

  $effect(() => demandTopics('auto-pnl', ['runtimeAccountKr', 'runtimeAccountUs']));

  const params = () => (typeof location === 'undefined' ? new URLSearchParams() : new URLSearchParams(location.search));
  function readAccount(): PortfolioAccount {
    return params().get('a') === 'toss' ? 'toss' : 'paper';
  }
  function readPeriod(): PnlPeriodId {
    const p = params().get('p');
    return (PNL_PERIODS as readonly string[]).includes(p ?? '') ? (p as PnlPeriodId) : 'month';
  }
  let account = $state<PortfolioAccount>(readAccount());
  let period = $state<PnlPeriodId>(readPeriod());
  $effect(() => {
    void router.route;
    account = readAccount();
    period = readPeriod();
  });
  /** 고른 계좌 · 기간은 주소 `?a=` · `?p=` 에(히스토리를 늘리지 않음 — 기본값은 지운다). */
  function write() {
    const q = params();
    if (account === 'paper') q.delete('a');
    else q.set('a', account);
    if (period === 'month') q.delete('p');
    else q.set('p', period);
    const qs = q.toString();
    history.replaceState(history.state, '', `${location.pathname}${qs ? `?${qs}` : ''}`);
  }

  let env = $state.raw<PnlEnvelope | null>(null);
  let error = $state<FetchError | null>(null);
  let loading = $state(false);
  let seq = 0;
  // 다시 읽는 계기 = 시장 · 계좌 · 그 시장 계좌 주제의 새 스냅샷(체결 · 잔고가 바뀌면 바뀐다).
  const accountTopic = $derived(market === 'KR' ? desk.runtimeAccountKr : desk.runtimeAccountUs);
  const snapshot = $derived(accountTopic.env?.snapshot_id ?? '');
  const trigger = $derived(`${market}|${account}|${snapshot}`);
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

  const d = $derived(env && env.data.market === market && env.data.account === account ? env.data : null);
  const money = $derived(moneyOf(d?.currency ?? null));
  const pctText = (v: string | null) => pctOf(v, true);
  const periodLabel = $derived(PERIOD_OPTIONS.find((o) => o.id === period)?.label ?? '');

  /**
   * 계좌 손익 한 줄 = 그 시장 계좌 주제의 계좌 손익 묶음(서버 `pnl`, 10-28 — 띠 · 포트폴리오 · 체결 기록과 같은 값, 같은 시각): 총손익(누적
   * 실현 + 수수료 뺀 평가손익), 누적 실현 · 수수료 뺀 평가손익 · 오늘 실현, 총평가 변동. 모의 계좌에만 있다 — 토스는 이 응답의 개설 이후 변동.
   */
  const block = $derived(account === 'paper' ? (accountTopic.env?.data.pnl ?? null) : null);
  const since = $derived(d?.periods.since_opening ?? null);
  const hero = $derived(
    account === 'paper'
      ? block?.total_pnl
        ? { label: block.total_pnl.label, change: block.total_pnl.amount, pct: block.total_pnl.pct, why: block.total_pnl.blank_reason }
        : { label: '총손익', change: null, pct: null, why: accountTopic.env?.data.pnl_blank_reason ?? '계좌 손익 묶음 받는 중' }
      : { label: d?.baseline ? '개설 이후 손익' : '첫 표본 이후 손익', change: since?.change ?? null, pct: since?.change_pct ?? null, why: since?.change_blank_reason ?? null },
  );

  /** 고른 기간의 총평가 변동(서버 `periods.<기간>`) — 폰 큰 숫자 · 곡선 머리. */
  const span = $derived(d ? d.periods[period] : null);
  const stats = $derived(d?.stats?.periods[period] ?? null);
  const kpis = $derived(d ? kpiCells(stats, d.stats_blank_reason, d.currency, d.rules) : []);
  const phoneStats = $derived<Stat[]>(kpis.map((k) => ({ label: k.label, value: k.value, tone: k.tone, why: headOf(k.why), hint: k.value === null ? k.why : [k.sub, k.tip].filter(Boolean).join('\n') || null })));
  const heroStats = $derived<Stat[]>(
    block
      ? [block.realized_since_opening, block.unrealized_after_fees, block.realized_today].map((f) => ({
          label: f.label,
          value: f.amount === null ? null : money(f.amount, true),
          tone: toneOf(f.amount),
          why: headOf(f.blank_reason),
          hint: f.blank_reason,
        }))
      : [],
  );
  const spanText = $derived(span === null ? null : span.change === null ? null : `${money(span.change, true)}${span.change_pct !== null ? ` · ${pctText(span.change_pct)}` : ''}`);

  /**
   * 곡선에서 짚은 점(정민님 11-03 — 손으로 누르면 그날 기록, 머리에 그날 날짜): 짚는 동안 머리 줄(폰 큰 숫자 · PC 곡선 머리)이 그 점의
   * 날짜 · 총평가 · 시작 대비 변동으로 바뀌고, 떼면 기간 요약으로 돌아온다. 값은 서버 점 그대로(`curvePick`).
   */
  let pick = $state.raw<CurvePick | null>(null);
  const pickHd = $derived(pick && d ? pickHead(pick, money) : null);
</script>

{#snippet spanTools()}
  {#if pickHd}
    <span class="span tnum" aria-live="polite">{pickHd.label} <span class="dir-{pickHd.tone ?? 'flat'}">{pickHd.value}</span>{pickHd.sub ? ` · ${pickHd.sub}` : ''}</span>
  {:else if span}
    <span class="span tnum dir-{toneOf(span.change) ?? 'flat'}" use:tip={span.change === null ? span.change_blank_reason : `${span.from_session ?? '개설'} ${money(span.from_total)} → ${span.to_provisional ? '지금' : (span.to_session ?? '')} ${money(span.to_total)}`}>
      {periodLabel} 총평가 변동 {spanText ?? '—'}
    </span>
  {/if}
{/snippet}

<div class="pnl">
  <div class="pick">
    <Segmented
      label="계좌"
      options={PORTFOLIO_ACCOUNTS}
      value={account}
      onchange={(a: PortfolioAccount) => {
        account = a;
        write();
      }}
    />
    <Segmented
      label="기간"
      options={PERIOD_OPTIONS}
      value={period}
      onchange={(p: PnlPeriodId) => {
        period = p;
        write();
      }}
    />
  </div>

  {#if !d}
    {#if error}
      <ErrorState {error} pending={loading} onretry={load} />
    {:else}
      <LoadingNote label="손익" />
    {/if}
  {:else if viewport.narrow}
    <!-- 폰(시안 pnlPhone): 기간 변동 큰 숫자 하나 + 곡선 → 숫자 여섯 → 계좌 손익 → 묶음 → 판매수익 → 합산 · 체결. -->
    <div class="ph">
      <PnlCurveHead {pick} {span} {periodLabel} {money} />
      <PnlCurve {d} height={170} onpick={(p) => (pick = p)} />
      <PhoneHead title="매매 성과" aside={stats && stats.sales !== null ? `매도 ${stats.sales}건` : null} />
      <PhoneStats label="매매 성과" stats={phoneStats} />
      {#if heroStats.length}
        <PhoneHead title={hero.label ?? '계좌 손익'} aside={hero.change === null ? null : `${money(hero.change, true)}${hero.pct ? ` · ${pctText(hero.pct)}` : ''}`} />
        <PhoneStats label="계좌 손익" stats={heroStats} />
      {/if}
      <PhoneHead title="전략 · 셋업별 성과" />
      <PnlGroups period={stats} why={d.stats_blank_reason} currency={d.currency} />
      <PhoneHead title="판매수익" />
      <SalesProfit sales={d.sales} why={d.sales_blank_reason} {market} {money} {pctText} />
      {#if account === 'paper'}
        <PhoneHead title="두 시장 합산" />
        <CombinedNav />
        {#if d.account_id}
          <PhoneHead title="주문 · 체결 기록" />
          <PnlLedger {market} accountId={d.account_id} trigger={snapshot} />
        {/if}
      {/if}
    </div>
  {:else}
    <section class="hero" aria-label="계좌 손익">
      <span class="lbl">{hero.label ?? '계좌 손익'}</span>
      <span class="big tnum dir-{toneOf(hero.change) ?? 'flat'}">{money(hero.change, true)}</span>
      {#if hero.pct}<span class="pct tnum dir-{toneOf(hero.pct) ?? 'flat'}">{pctText(hero.pct)}</span>{/if}
      {#if hero.change === null && hero.why}<span class="why">{hero.why}</span>{/if}
      {#if block}
        <span class="sub tnum">
          {#each [block.realized_since_opening, block.unrealized_after_fees, block.realized_today] as f (f.label)}
            <span class="bf" use:tip={f.amount === null ? f.blank_reason : null}>{f.label} <span class="dir-{toneOf(f.amount) ?? 'flat'}">{f.amount === null ? '—' : money(f.amount, true)}</span></span>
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

    <section class="kpis" aria-label="{periodLabel} 매매 성과">
      {#each kpis as k (k.key)}
        <div class="kpi" use:tip={k.value === null ? k.why : k.tip}>
          <span class="l">{k.label}</span>
          {#if k.value !== null}
            <span class="v tnum dir-{k.tone ?? 'flat'}">{k.value}</span>
            {#if k.sub}<span class="s tnum">{k.sub}</span>{/if}
          {:else}
            <span class="v none">—</span>
            <span class="s">{headOf(k.why) ?? ''}</span>
          {/if}
        </div>
      {/each}
    </section>

    <div class="row two">
      <Section dense id="pnl-curve" title="계좌 곡선" tools={spanTools}>
        <PnlCurve {d} onpick={(p) => (pick = p)} />
      </Section>
      <Section dense id="pnl-calendar" title="날마다 실현">
        <PnlCalendar {d} />
      </Section>
    </div>

    <div class="row three">
      <Section dense id="pnl-groups" title="전략 · 셋업별 성과">
        <PnlGroups period={stats} why={d.stats_blank_reason} currency={d.currency} />
      </Section>
      <Section dense id="pnl-sales" title="판매수익">
        <SalesProfit sales={d.sales} why={d.sales_blank_reason} {market} {money} {pctText} />
      </Section>
    </div>

    {#if account === 'paper'}
      <Section dense id="pnl-combined" title="두 시장 합산">
        <CombinedNav />
      </Section>
      {#if d.account_id}
        <Section dense id="pnl-book" title="주문 · 체결 기록">
          <PnlLedger {market} accountId={d.account_id} trigger={snapshot} />
        </Section>
      {/if}
    {/if}
  {/if}
</div>
<AiGateOutcome {market} />

<style>
  .pnl {
    display: grid;
    gap: var(--sp-24);
    min-width: 0;
  }

  .pick {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--sp-8) var(--sp-16);
  }

  .ph {
    display: grid;
    min-width: 0;
  }

  /* 계좌 손익 한 줄 — 큰 숫자 · 등락률 · 보조 두 줄을 한 줄로 흘린다. */
  .hero {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px var(--sp-16);
  }

  .lbl {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .big {
    font-size: 28px;
    font-weight: 700;
    line-height: 1.2;
    color: var(--ink);
  }

  .pct {
    font-size: var(--fs-15);
    font-weight: 600;
  }

  .sub {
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

  /* 숫자 여섯 — 상자 대신 위 · 아래 가는 선과 칸 사이 세로선. */
  .kpis {
    display: grid;
    grid-template-columns: repeat(6, minmax(0, 1fr));
    border-top: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
  }

  .kpi {
    display: grid;
    align-content: start;
    gap: 2px;
    min-width: 0;
    padding: 14px 18px;
    border-left: 1px solid var(--line2);
  }

  .kpi:first-child {
    padding-left: 0;
    border-left: 0;
  }

  .kpi .l {
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .kpi .v {
    overflow: hidden;
    font-family: var(--f-mono);
    font-size: 22px;
    font-weight: 500;
    color: var(--ink);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .kpi .v.none {
    color: var(--ink3);
  }

  .kpi .s {
    overflow: hidden;
    font-size: var(--fs-12);
    color: var(--ink3);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .row {
    display: grid;
    gap: var(--sp-24);
    min-width: 0;
  }

  .span {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  /* PC(1100 이상) — 곡선 8 : 달력 4, 묶음 7 : 판매수익 5(12칸 격자). 그보다 좁으면 한 열. */
  @media (min-width: 1100px) {
    .row.two {
      grid-template-columns: minmax(0, 8fr) minmax(0, 4fr);
    }

    .row.three {
      grid-template-columns: minmax(0, 7fr) minmax(0, 5fr);
    }
  }

  @media (max-width: 1099px) {
    .kpis {
      grid-template-columns: repeat(3, minmax(0, 1fr));
    }

    .kpi:nth-child(3n + 1) {
      padding-left: 0;
      border-left: 0;
    }

    .kpi:nth-child(n + 4) {
      border-top: 1px solid var(--line2);
    }
  }
</style>
