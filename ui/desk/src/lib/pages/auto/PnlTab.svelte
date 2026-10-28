<script lang="ts">
  /**
   * 자동매매 · 수익(정민님 2026-10-27 "날짜별 pnl 보는 탭 … 일별 pnl 월별 pnl … 누적으로 보면서 성장을 한눈에 볼 수 있는 차트 … 일 주 월
   * 단위로 나눠서 볼 수 있는 차트는 하나로 두고 버튼 누르면 보여주는축을 바꿔주는거지" → 시안 V2 "둘다 브이 투로 가자"): 개설 이후 손익 큰 숫자 ·
   * [일 | 주 | 월] 한 차트 · 오늘 · 이번 주 · 이번 달 · 달력(그날 총평가 변화) · 월별(실현 · 평가 변화 · 수수료) · 날짜별.
   * 값은 모두 서버 `ui.runtime_pnl.v1`(요청 때 읽음) — 화면은 단위 글자와 좌표만. 기록 없는 날은 빈 점 · 점선 칸으로 그리고 사유를 단다
   * (0 이 아니다). 모의 = 증권사 마감 잔고 기록 기준(개설 금액부터), 실계좌 = 토스 표본(입출금이 섞임 — 서버 `flows_unknown`).
   * 레퍼런스: 토스증권 수익 분석(월 수익 내역) · 바이낸스 손익 분석(일별 막대 ↔ 달력 · 누적) · Weezpr(기간 칩 + 누적 선 + 달력).
   * 복원한 마감(증권사 체결 내역과 그날 종가 — 서버 `close_basis` RESTORED_FROM_BROKER_FILLS)은 조용히 가른다: 곡선 네모 점 · 달력 모서리 점 ·
   * 날짜별 "복원" 꼬리표. 날짜를 누르면 그날 시트 — 마감 기준 문장 · 실현 · 평가 변화 · 수수료(증권사 값 옆에 모의 수수료표 계산) · 복원 내역.
   */
  import { desk, requestRuntime } from '../../data/client.svelte';
  import type { FetchError } from '../../data/protocol';
  import type { RuntimeMarket } from '../../data/runtime';
  import { calendarWeeks, curvePoints, decimal, feeLines, monthsOf, PNL_SCALES, RESTORED_CLOSE, type PnlDay, type PnlEnvelope, type PnlPeriod, type PnlScale } from '../../data/runtimePnl';
  import { PORTFOLIO_ACCOUNTS, type PortfolioAccount } from '../../nav';
  import { router } from '../../router.svelte';
  import Sheet from '../../shell/Sheet.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import PhoneBig from '../../widgets/PhoneBig.svelte';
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

  const restoredDay = (x: PnlDay) => x.close_basis === RESTORED_CLOSE;
  const restoredPts = $derived(pts.filter((p) => p.restored).length);
  const chartLegend = $derived.by(() => {
    const gaps = pts.filter((p) => p.value === null).length;
    return [
      gaps ? `점선 = 마감 기록 없는 구간 ${gaps}${scale === 'day' ? '일' : '점'}` : null,
      pts.at(-1)?.provisional ? '빈 점 = 오늘(진행 중)' : null,
      restoredPts ? `네모 점 = 복원한 마감${scale === 'day' ? ` ${restoredPts}일` : ''}` : null,
    ].filter((x): x is string => x !== null);
  });
  const monthHasRestored = $derived(weeks.flat().some((c) => c?.day && restoredDay(c.day)));
  /** 서버 규칙 문장에서 코드 괄호를 뺀 첫 마디(화면 문장 — 규칙 원문은 서버 `rules`). */
  const ruleLine = (key: string, part = 0) => {
    const text = d?.rules[key];
    if (!text) return null;
    const clause = text.replace(/\([A-Z0-9_]+\)/g, '').split(/ — |; /)[part];
    return clause ? clause.trim() : null;
  };

  // 날짜 시트 — 날짜별 줄 · 달력 칸을 누르면 그날.
  let sel = $state.raw<PnlDay | null>(null);
  const WEEKDAY = ['일', '월', '화', '수', '목', '금', '토'];
  const dayTitle = (session: string) => {
    const [y, m, dd] = session.split('-').map(Number);
    return `${m}월 ${dd}일 (${WEEKDAY[new Date(Date.UTC(y, m - 1, dd)).getUTCDay()]})`;
  };
  const unit = $derived(krw ? '원' : (d?.currency ?? ''));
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
                {@const cd = c.day}
                <button
                  type="button"
                  class="c tnum press"
                  class:nod={cd.close_total === null}
                  class:up={dir(v) === 'up'}
                  class:down={dir(v) === 'down'}
                  class:now={c.date === today}
                  class:rst={restoredDay(cd)}
                  aria-label="{dayTitle(c.date)} 자세히"
                  use:tip={v === null ? (cd.change_blank_reason ?? cd.close_total_blank_reason) : `${c.date} · ${money(v, true)}${cd.change_pct ? ` (${pctText(cd.change_pct)})` : ''}${cd.close_total ? ` · 마감 ${money(cd.close_total)}` : ''}${restoredDay(cd) ? ' · 복원 마감' : ''}`}
                  onclick={() => (sel = cd)}
                >
                  {Number(c.date.slice(8))}
                  <i>{v !== null ? short(v) : cd.close_total !== null ? '—' : '없음'}</i>
                </button>
              {/if}
            {/each}
          {/each}
        </div>
        <p class="note">
          칸 = 앞 거래일 마감 대비 총평가 변화 · 테두리 = 오늘 · 점선 = 마감 기록 없음{monthHasRestored ? ' · 모서리 점 = 복원한 마감' : ''}
        </p>
      </section>
    {/if}

    <section class="months" aria-label="월별 손익">
      <h3>월별</h3>
      {#each d.months as m (m.month)}
        <div class="mh">
          <div class="ml">
            <span class="mt">{m.month.replace('-', '년 ')}월{m.to_provisional ? ' · 진행 중' : ''}</span>
            <span class="ms">거래일 {m.sessions ?? '—'} · 기록 {m.sessions_with_record ?? '—'}{m.sessions_restored ? `(복원 ${m.sessions_restored})` : ''}</span>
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
        {#each feeLines(m) as fl (fl.label)}
          <div class="mrow"><span>{fl.label}</span><span class="tnum" use:tip={fl.value === null ? fl.why : null}>{fl.value !== null ? money(fl.value) : firstClause(fl.why) || '—'}</span></div>
        {/each}
      {/each}
    </section>

    <section class="days" aria-label="날짜별 손익">
      <h3>날짜별</h3>
      {#each [...d.days].reverse().slice(0, 30) as x (x.session)}
        <button type="button" class="dr press" aria-label="{dayTitle(x.session)} 자세히" onclick={() => (sel = x)}>
          <span class="dl">
            <span class="dt tnum">{x.session.slice(5).replace('-', '.')}{x.provisional ? ' · 진행 중' : ''}{#if restoredDay(x)}<span class="tag">복원</span>{/if}{#if x.close_restated}<span class="tag" use:tip={x.restatement?.cause ?? null}>정정</span>{/if}</span>
            <span class="ds tnum">{x.close_total !== null ? `총평가 ${money(x.close_total)}` : firstClause(x.close_total_blank_reason) || '마감 기록 없음'}</span>
          </span>
          <span class="dv tnum dir-{dir(x.change)}" class:none={x.change === null}>{x.change !== null ? money(x.change, true) : x.close_total !== null ? '앞 마감 없음' : ''}<span class="go" aria-hidden="true">›</span></span>
        </button>
      {/each}
    </section>

    <Sheet open={sel !== null} onclose={() => (sel = null)} label="{sel ? dayTitle(sel.session) : '날짜'} 손익">
      {#snippet head()}
        <div class="sh-head">
          <span class="sh-t tnum">{sel ? dayTitle(sel.session) : ''}</span>
          {#if sel && restoredDay(sel)}<span class="tag">복원</span>{/if}
          {#if sel?.close_restated}<span class="tag">정정</span>{/if}
          {#if sel?.provisional}<span class="sh-a">{sel.provisional_reason ? '정산 전 잠정' : '진행 중'}</span>{/if}
        </div>
      {/snippet}
      {#if sel}
        {@const x = sel}
        {@const fees = feeLines(x)}
        <div class="dsheet">
          {#if x.close_total !== null}
            <PhoneBig label={x.provisional ? '지금 총평가' : '마감 총평가'} value={decimalText(x.close_total)} {unit} sub={x.provisional_reason ?? x.close_basis_text}>
              {#if x.change !== null}
                <p class="ret tnum dir-{dir(x.change)}">{money(x.change, true)}{x.change_pct ? ` (${pctText(x.change_pct)})` : ''}<span class="ret-k">앞 거래일 대비</span></p>
              {:else if x.change_blank_reason}
                <p class="why">앞 거래일 대비 없음 — {x.change_blank_reason}</p>
              {/if}
            </PhoneBig>
          {:else}
            <!-- 복원을 시도한 날은 첫 마디만 — 빠진 값은 아래 복원 내역의 그 줄에. -->
            <p class="why">{(x.restored ? firstClause(x.close_total_blank_reason) : x.close_total_blank_reason) || '마감 기록 없음'}</p>
          {/if}
          <dl class="kv">
            <div>
              <dt>실현손익</dt>
              <dd class="tnum dir-{dir(x.realized)}">{money(x.realized, true)}{x.realized_sells ? ` · 매도 ${x.realized_sells}건` : ''}</dd>
            </div>
            <div>
              <dt>평가손익 변화</dt>
              <dd class="tnum dir-{dir(x.unrealized_change)}">{money(x.unrealized_change, true)}</dd>
            </div>
            {#each fees as fl (fl.label)}
              <div>
                <dt>{fl.label}</dt>
                <dd class="tnum" use:tip={fl.value === null ? fl.why : null}>{fl.value !== null ? money(fl.value) : firstClause(fl.why) || '—'}</dd>
              </div>
            {/each}
          </dl>
          {#if fees.length > 1 && ruleLine('fees_restored', 1)}<p class="sh-note">{ruleLine('fees_restored', 1)}</p>{/if}
          {#if x.close_restated && x.original}
            <p class="sh-note tnum">정정 전 마감 기록 {money(x.original.close_total)}{x.restatement ? ` — ${x.restatement.cause}` : ''}</p>
          {/if}
          <!-- 복원한 날 = 그 계산, 복원하지 못한 날(마감 없음) = 채운 값과 빠진 값(정민님은 무엇이 빠졌는지 보고 싶어 함 — 2f 10-27). -->
          {#if x.restored && (restoredDay(x) || x.close_total === null)}
            {@const r = x.restored}
            <h4>복원 내역</h4>
            <dl class="kv">
              {#if r.total === null}
                <div class="miss"><dt>복원 마감</dt><dd>계산 못 함</dd></div>
              {/if}
              <div><dt>현금</dt><dd class="tnum">{money(r.cash)}</dd></div>
              <div class:miss={r.holdings_value === null}>
                <dt>보유 평가</dt>
                <dd class="tnum">{r.holdings_value !== null ? money(r.holdings_value) : '빠짐'}</dd>
                {#if r.holdings_value === null && r.holdings_value_blank_reason}<dd class="reason">{r.holdings_value_blank_reason}</dd>{/if}
              </div>
              {#each r.prices as p (p.symbol)}
                <div class="sub" class:miss={p.close === null}>
                  <dt class="tnum">{p.symbol} {p.qty !== null ? `${decimalText(p.qty)}주` : ''} × 종가</dt>
                  <dd class="tnum" use:tip={p.close === null ? p.close_blank_reason : null}>{p.close !== null ? money(p.close) : '종가 없음'}{#if p.bar_day}<small>{p.bar_day.slice(5).replace('-', '.')} 일봉</small>{/if}</dd>
                </div>
              {/each}
              <div><dt>체결</dt><dd class="tnum">그날 {r.fill_count ?? '—'}건 · 개설 이후 {r.fills_through ?? '—'}건</dd></div>
            </dl>
            {#if ruleLine('restored')}<p class="sh-note">{ruleLine('restored')}</p>{/if}
          {/if}
        </div>
      {/if}
    </Sheet>
  {/if}
</div>

<style>
  /* 폰 · 좁은 화면 = 한 열(읽는 폭 720). */
  .pnl {
    display: grid;
    gap: var(--sp-24);
    min-width: 0;
    max-width: 720px;
  }

  /* PC = 두 열(정민님 10-28 "pc화면 모바일화면은 배치 다르게"): 큰 숫자 | 오늘 · 이번 주 · 이번 달, 차트 | 달력, 월별 | 날짜별.
     레퍼런스: Weezpr(넓은 곡선 옆 요약 열) · TradeZella(넓은 칸 월 달력). */
  @media (min-width: 1100px) {
    .pnl {
      max-width: 1600px;
      grid-template-columns: minmax(0, 3fr) minmax(0, 2fr);
      grid-template-areas:
        'pick   pick'
        'hero   stats'
        'chart  cal'
        'months days';
      column-gap: 48px;
      align-items: start;
    }

    .pick {
      grid-area: pick;
    }

    .hero {
      grid-area: hero;
    }

    .stats {
      grid-area: stats;
      align-self: end;
    }

    .chart {
      grid-area: chart;
    }

    .cal {
      grid-area: cal;
    }

    .months {
      grid-area: months;
    }

    .days {
      grid-area: days;
    }

    .pnl > :global(.state),
    .pnl > :global(p) {
      grid-column: 1 / -1;
    }

    svg {
      max-height: none;
    }

    .c {
      min-height: 64px;
      padding-top: 8px;
      font-size: var(--fs-14, 14px);
    }

    .c i {
      font-size: var(--fs-12);
    }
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
    position: relative;
    display: grid;
    justify-items: center;
    align-content: start;
    gap: 1px;
    min-width: 0;
    min-height: 48px;
    padding: 6px 0 0;
    border: 0;
    border-radius: 8px;
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink);
    background: var(--s1);
  }

  button.c {
    cursor: pointer;
  }

  /* 복원한 마감 — 모서리 작은 네모(곡선의 네모 점과 같은 표지). */
  .c.rst::after {
    content: '';
    position: absolute;
    top: 5px;
    right: 5px;
    width: 4px;
    height: 4px;
    background: var(--ink3);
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

  .dr {
    width: 100%;
    padding: 0;
    border-width: 0 0 1px;
    background: none;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .dv.none {
    font-size: var(--fs-13);
    font-weight: 400;
    color: var(--ink3);
  }

  .go {
    margin-left: 8px;
    font-weight: 400;
    color: var(--ink3);
  }

  /* 복원 꼬리표 — 조용히(흐린 글자 · 가는 테두리). */
  .tag {
    display: inline-block;
    margin-left: 6px;
    padding: 0 4px;
    border: 1px solid var(--line2);
    border-radius: 4px;
    font-size: 11px;
    font-weight: 400;
    line-height: 16px;
    color: var(--ink3);
    vertical-align: 2px;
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

  .sh-head {
    display: flex;
    align-items: baseline;
    gap: 8px;
    width: 100%;
    max-width: 688px;
    margin-inline: auto;
  }

  .sh-t {
    font-size: 19px;
    font-weight: 600;
    color: var(--ink);
  }

  .sh-a {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .sh-head .tag {
    margin-left: 0;
    vertical-align: 0;
  }

  .dsheet {
    display: grid;
    gap: 8px;
    width: 100%;
    max-width: 720px;
    margin-inline: auto;
    padding: 0 16px 24px;
  }

  .ret {
    margin: -4px 0 4px;
    font-size: var(--fs-15);
    font-weight: 600;
  }

  .ret-k {
    margin-left: 6px;
    font-size: var(--fs-12);
    font-weight: 400;
    color: var(--ink3);
  }

  .kv {
    display: grid;
    margin: 0;
  }

  .kv > div {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 12px;
    min-height: 40px;
    padding-block: 10px;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-14, 14px);
  }

  .kv dt {
    color: var(--ink2);
  }

  .kv dd {
    margin: 0;
    text-align: right;
    color: var(--ink);
  }

  .kv > div:has(.reason) {
    flex-wrap: wrap;
    row-gap: 4px;
  }

  .kv .reason {
    flex-basis: 100%;
    text-align: left;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  /* 빠진 값 — 경고색(값이 없다는 사실), 금액 색이 아님. */
  .kv .miss > dd:not(.reason) {
    color: var(--warn);
  }

  .kv .sub {
    min-height: 32px;
    padding-left: 12px;
    font-size: var(--fs-13);
  }

  .kv small {
    margin-left: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  h4 {
    margin: 12px 0 0;
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
  }

  .sh-note {
    margin: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .mrow {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    min-height: 40px;
    align-items: center;
    padding-left: 12px;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-14, 14px);
    color: var(--ink2);
  }

  /* 이름은 한 줄 그대로, 값 칸(긴 사유 포함)이 줄어든다 — 10-27 실화면: 미장 사유가 길어 "수수료 · 세 / 금"으로 꺾임. */
  .mrow > span:first-child {
    flex: none;
  }

  .mrow > span:last-child {
    min-width: 0;
    text-align: right;
  }

  .mrow > span:last-child,
  .st .sw {
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    overflow: hidden;
  }
</style>
