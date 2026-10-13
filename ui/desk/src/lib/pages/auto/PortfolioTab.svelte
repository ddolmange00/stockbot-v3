<script lang="ts">
  /**
   * 자동매매 · 포트폴리오 — plan/UI.md §5.2 P1–P6, 원천 §18 `ui.runtime_portfolio.v1`(요청 때 읽음) + §16 `ui.runtime_account.v1`
   * (두 시장의 Shadow 계좌 · 장부 원문) + `ui.runtime_health.v1`(전략 패키지). 2026-09-26 대표님 결정으로 Shadow 가상 장부의 정본
   * 자리다(계좌 페이지는 Toss 실계좌만). 통화는 시장별로 — [합산]은 서버의 표시용 원화 환산(`combined`, 시장 띠의 USD/KRW,
   * 사이징에 쓰지 않음)을 그대로 보인다. 평가 NAV·평가 손익·R 은 러너 표시 평가(세대 10), 세션 곡선의 최대 낙폭은 집행 커널
   * 함수 값이다. 러너가 게시하지 않는 값은 서버가 칸(zone)까지 정해 보낸 공백 줄로만 말한다. 계좌 주제의 스냅샷이 바뀌면 다시
   * 읽는다(폴링 없음).
   */
  import { demandTopics, desk, exposeLive, requestRuntime } from '../../data/client.svelte';
  import type { FetchError } from '../../data/protocol';
  import type { RuntimeMarket, RuntimePortfolioEnvelope } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { reasonText } from '../../blank';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import { STOP_LINES } from './stopLadder';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Sparkline from '../../widgets/Sparkline.svelte';
  import Absent from '../../widgets/state/Absent.svelte';
  import GapFold from '../../widgets/state/GapFold.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Term from '../../widgets/Term.svelte';
  import RowDefects from '../brief/RowDefects.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import { ends, gapLabel, gapsIn, sealedSeries, shareText } from './ledger';
  import Section from './Section.svelte';
  import NavCurve from './NavCurve.svelte';
  import RiskBudgetBar from './RiskBudgetBar.svelte';
  import ShadowBook from './ShadowBook.svelte';
  import { bpText, rText } from '../../data/valuation';
  import { MARKET_WORD, absentShort, controlLine, decimalDirection, decimalText, heldCount, markCell, moneyText, sourceLine, notHeld, notHeldNote, raiseCell, scenarioCell } from './view';

  $effect(() => demandTopics('auto-portfolio', ['runtimeAccountKr', 'runtimeAccountUs', 'runtimeSystem']));

  let market = $state<RuntimeMarket>('KR');
  let showCombined = $state(false);
  /** 서버의 표시용 합산(두 시장 계좌 모델에 같은 값이 실린다 — 국장 쪽을 읽는다). */
  const combined = $derived(desk.runtimeAccountKr.env?.data.combined ?? desk.runtimeAccountUs.env?.data.combined ?? null);
  let env = $state.raw<RuntimePortfolioEnvelope | null>(null);
  let error = $state<FetchError | null>(null);
  let loading = $state(false);
  let seq = 0;

  const accountTopic = $derived(market === 'KR' ? desk.runtimeAccountKr : desk.runtimeAccountUs);
  /** 다시 읽는 계기 = 시장 선택 · 그 시장 Shadow 계좌 주제의 새 스냅샷(체결·예약이 바뀌면 바뀐다). */
  const trigger = $derived(`${market}|${accountTopic.env?.snapshot_id ?? ''}`);

  function load() {
    const mine = ++seq;
    loading = true;
    void requestRuntime({ kind: 'portfolio', market }).then((outcome) => {
      if (mine !== seq) return;
      loading = false;
      if (outcome.kind === 'error') {
        error = outcome.error;
        return;
      }
      error = null;
      if (outcome.env.schema === 'ui.runtime_portfolio.v1') env = outcome.env;
    });
  }

  $effect(() => {
    void trigger;
    load();
  });

  const d = $derived(env !== null && env.data.market === market ? env.data : null);
  // ⑩ 보이는 종목을 수집기가 오늘 1분봉으로 받게 알린다(정민님 결정 2026-10-13 — 수요 알림만, 판정·주문과 무관). 보유 목록.
  $effect(() => {
    if (!d?.holdings) return;
    return exposeLive('LIST', d.holdings.flatMap((h) => (h.symbol ? [{ market, symbol: h.symbol }] : [])));
  });
  // 고른 시장의 러너 원천이 준비되지 않았으면 구획은 짧은 말만 — 사유 전문은 맨 위 한 줄(2026-10-11 D1).
  const selShort = $derived.by(() => {
    const src = (market === 'KR' ? desk.runtimeAccountKr : desk.runtimeAccountUs).env?.data.runtime_source ?? null;
    return src ? absentShort(src) : null;
  });
  const packages = $derived(desk.runtimeSystem.env?.data.packages ?? null);

  function openPosition(id: string, event: Event) {
    overlays.open('drawer', { type: 'runtimePosition', id }, { returnFocus: event.currentTarget as HTMLElement });
  }

  function nameOf(r: { name: string | null; symbol: string | null; instrument_id: string }): string {
    return r.name ?? r.symbol ?? r.instrument_id;
  }

  /** 도넛 조각(배치 — 서버 bp 를 호 길이로). 조각 사이 틈 1.5° · 0 인 칸은 그리지 않는다. */
  function arcs(parts: { key: string; share_bp: number | null }[]): { key: string; d: string }[] {
    const R = 42;
    const out: { key: string; d: string }[] = [];
    let start = -90;
    for (const p of parts) {
      const bp = p.share_bp ?? 0;
      if (bp <= 0) continue;
      const sweep = (bp / 10_000) * 360;
      const a0 = ((start + 0.75) * Math.PI) / 180;
      const a1 = ((start + Math.max(sweep - 0.75, 0.76)) * Math.PI) / 180;
      const large = sweep > 180 ? 1 : 0;
      out.push({ key: p.key, d: `M ${50 + R * Math.cos(a0)} ${50 + R * Math.sin(a0)} A ${R} ${R} 0 ${large} 1 ${50 + R * Math.cos(a1)} ${50 + R * Math.sin(a1)}` });
      start += sweep;
    }
    return out;
  }
</script>

<div class="pf" data-market={market}>
  <div class="toggle" role="group" aria-label="시장">
    {#each ['KR', 'US'] as const as m (m)}
      <button type="button" class="chip" aria-pressed={market === m} onclick={() => (market = m)}>{MARKET_WORD[m]} {m === 'KR' ? 'KRW' : 'USD'}</button>
    {/each}
    <button
      type="button"
      class="chip"
      aria-pressed={showCombined}
      aria-disabled={combined === null}
      use:tip={combined === null ? '합산 — 러너 계좌 모델을 받는 중(또는 세대 10 이전 모델)' : (combined.blank_reason ?? combined.note)}
      onclick={() => {
        if (combined !== null) showCombined = !showCombined;
      }}>합산(원화 환산)</button>
  </div>
  {#if showCombined && combined}
    <p class="combined" class:stale={combined.status !== 'LIVE'}>
      합산 {combined.total ? `${decimalText(combined.total)}원` : '—'}
      <span class="dim">= 국장 {combined.kr_nav ? `${decimalText(combined.kr_nav)}원` : '—'} + 미장 {combined.us_nav ? `${decimalText(combined.us_nav)} USD` : '—'} × {combined.fx?.rate ? decimalText(combined.fx.rate) : '환율 —'}{combined.fx?.as_of ? ` (${kstStamp(combined.fx.as_of, now.minute)})` : ''} · 표시용 — 두 시장 자본은 독립, 환율은 사이징에 쓰지 않음</span>
      {#if combined.blank_reason}<span class="why">{combined.blank_reason}</span>{/if}
    </p>
  {/if}

  <!-- P1 NAV 판독줄 — 통화별로 나눠 두 시장을 한 번에(합산 없음) -->
  <Section id="pf-p1" title="장부 판독줄 — Shadow 가상 장부(브로커 계좌 아님 · 주문 없음)">
    <div class="p1">
      {#each ['KR', 'US'] as const as m (m)}
        {@const t = m === 'KR' ? desk.runtimeAccountKr : desk.runtimeAccountUs}
        <TopicBody state={t} topic={m === 'KR' ? 'runtimeAccountKr' : 'runtimeAccountUs'}>
          {#snippet skeleton()}<SkLines lines={2} />{/snippet}
          {#snippet children(acc)}
            {@const src = sourceLine(acc.data.runtime_source)}
            <div class="p1row" class:sel={m === market}>
              <span class="mk">{MARKET_WORD[m]}</span>
              {#if acc.data.account}
                {@const a = acc.data.account}
                <dl class="readout">
                  <div><dt>시작 자본</dt><dd class="tnum">{moneyText(a.opening, a.currency)}</dd></div>
                  <div><dt>현금</dt><dd class="tnum">{moneyText(a.cash, a.currency)}</dd></div>
                  <div><dt>예약</dt><dd class="tnum">{moneyText(a.reserved, a.currency)}</dd></div>
                  <div><dt>투입(원가)</dt><dd class="tnum">{moneyText(a.deployed, a.currency)}</dd></div>
                  <div><dt>누적 실현 손익</dt><dd class="tnum dir-{decimalDirection(a.realized_pnl)}">{moneyText(a.realized_pnl, a.currency)}</dd></div>
                  <div><dt>수수료(누적 · 보유분)</dt><dd class="tnum">{moneyText(a.accrued_fee, a.currency)} · {moneyText(a.open_fee_basis, a.currency)}</dd></div>
                  <div><dt>보유 로트</dt><dd class="tnum">{acc.data.lots?.length ?? '—'}</dd></div>
                  {#if acc.data.valuation}
                    {@const v = acc.data.valuation}
                    <div><dt>평가 NAV</dt><dd class="tnum" class:stale={v.status === 'STALE'} use:tip={v.blank_reason}>{v.nav_mark ? moneyText(v.nav_mark, a.currency) : '—'}</dd></div>
                    <div><dt>평가 손익(청산 수수료 뺌)</dt><dd class="tnum dir-{decimalDirection(v.unrealized_net)}" class:stale={v.status === 'STALE'} use:tip={v.blank_reason}>{v.unrealized_net ? moneyText(v.unrealized_net, a.currency) : '—'}{v.unrealized_net_bp_of_book !== null ? ` · ${bpText(v.unrealized_net_bp_of_book)}` : ''}</dd></div>
                  {/if}
                </dl>
              {:else}
                <Absent what="Shadow 계좌" reason={[acc.data.account_blank_reason, `원천 ${src.text}`].filter(Boolean).join(' · ')} short={absentShort(acc.data.runtime_source)} />
              {/if}
              {#if acc.data.account || !absentShort(acc.data.runtime_source)}<span class="src tone-{src.tone}" use:tip={src.tip}>{src.text}</span>{/if}
            </div>
          {/snippet}
        </TopicBody>
      {/each}
      {#if d}
        <GapFold gaps={gapsIn(d.gaps, 'P1')} label={gapLabel} />
      {/if}
    </div>
  </Section>

  {#if error && d === null}
    <ErrorState {error} pending={loading} onretry={load} />
  {:else if d === null}
    <SkLines lines={10} />
  {:else}
    {#if d.blank_reason}<p class="note warn">{MARKET_WORD[market]} 포트폴리오 — {d.blank_reason}</p>{/if}
    {#if error}<ErrorState {error} pending={loading} onretry={load} compact />{/if}
    <div class="grid">
      <!-- P2 곡선 — 세션 마감 NAV(자산 곡선 · 평가 NAV, 세대 20) 위, 봉인 세션의 원가 기준 장부 아래 -->
      <div class="p2">
        <Section id="pf-p2" title="자산 곡선 · 세션 장부" meta={d.sessions ? { tone: 'muted', text: `세션 ${d.sessions.total_count} · 봉인 ${d.sessions.sealed_in_rows}` } : null}>
          <NavCurve nav={d.nav_history} sessionDates={(d.sessions?.rows ?? []).map((r) => r.session).filter((x): x is string => x !== null)} currency={d.account?.currency ?? null} />
          <h3>봉인 세션 장부</h3>
          {#if d.sessions}
            {@const series = sealedSeries(d.sessions.rows)}
            {#if series.length >= 2}
              <Sparkline points={series} height={56} label="봉인 세션 원가 기준 장부" />
            {/if}
            {#if d.sessions.drawdown}
              {@const dd = d.sessions.drawdown}
              <p class="sub" use:tip={dd.peak_run_id ? `고점 ${dd.peak_run_id} → 저점 ${dd.trough_run_id ?? '—'}` : null}>
                최대 낙폭(봉인 장부, 원가 기준) {dd.max_drawdown !== null ? `${decimalText(dd.max_drawdown)}${dd.max_drawdown_bp !== null ? ` · ${bpText(-dd.max_drawdown_bp)}` : ''}` : '—'} · 세션 {dd.points}{dd.blank_reason ? ` — ${dd.blank_reason}` : ''}
              </p>
            {/if}
            {#if d.sessions.rows.length === 0}
              <p class="blank">이 계좌의 결정 기록(세션) 없음</p>
            {:else}
              <div class="tbl-wrap">
                <table class="tbl">
                  <thead><tr><th>세션</th><th>봉인</th><th class="num" use:tip={'계좌의 누적 실현 손익을 봉인 시점에 적은 값 — 그 세션 하루치가 아니다'}>누적 실현(봉인 시점)</th><th class="num">원가 기준 장부</th></tr></thead>
                  <tbody>
                    {#each d.sessions.rows as s (s.run_id)}
                      <tr>
                        <td class="tnum" use:tip={s.run_id}>{s.session ?? s.run_id}</td>
                        <td class="tnum" use:tip={s.blank_reason}>{s.sealed_at ? kstStamp(s.sealed_at, now.minute) : '봉인 전'}</td>
                        <td class="num tnum dir-{decimalDirection(s.books?.realized_pnl ?? null)}">{s.books ? moneyText(s.books.realized_pnl, d.account?.currency ?? null) : '—'}</td>
                        <td class="num tnum">{s.books ? moneyText(s.books.book_at_cost, d.account?.currency ?? null) : '—'}</td>
                      </tr>
                    {/each}
                  </tbody>
                </table>
              </div>
            {/if}
          {:else}
            <Absent what="세션 장부" reason={d.account_blank_reason} short={selShort} />
          {/if}
          <div class="gaps"><GapFold gaps={gapsIn(d.gaps, 'P2')} label={gapLabel} /></div>
        </Section>
      </div>

      <!-- P3 배분 — 원가 기준 장부의 칸 · 슬리브 -->
      <div class="p3">
        <Section id="pf-p3" title="배분(원가 기준)" meta={d.allocation ? { tone: d.allocation.sleeves_match_deployed ? 'muted' : 'warn', text: d.allocation.sleeves_match_deployed ? '슬리브 원가 = 투입 원가' : '슬리브 원가 ≠ 투입 원가(러너 관리 상태와 장부가 다름)' } : null}>
          {#if d.allocation}
            {@const al = d.allocation}
            <div class="alloc">
              <svg class="donut" viewBox="0 0 100 100" role="img" aria-label="원가 기준 장부 배분">
                <circle cx="50" cy="50" r="42" class="track" />
                {#each arcs(al.components) as a (a.key)}<path d={a.d} class="arc arc-{a.key}" />{/each}
                <text x="50" y="48" class="c1">원가 기준</text>
                <text x="50" y="58" class="c2 tnum">{decimalText(al.book_at_cost)}</text>
              </svg>
              <ul class="legend">
                {#each al.components as c (c.key)}
                  <li><span class="sw arc-{c.key}" aria-hidden="true"></span><Term domain="bookComponent" code={c.key} /> <span class="tnum">{shareText(c.share_bp)}</span> <span class="dim tnum">{decimalText(c.amount)}</span></li>
                {/each}
              </ul>
            </div>
            <h3>슬리브(보유 원가 안의 비중)</h3>
            <ul class="bars">
              {#each al.by_sleeve as s (s.sleeve)}
                <li>
                  <span class="lbl"><Term domain="sleeve" code={s.sleeve} /> · {s.positions}건</span>
                  <span class="bar" aria-hidden="true"><span style:width="{(s.share_bp ?? 0) / 100}%"></span></span>
                  <span class="tnum">{shareText(s.share_bp)} · {decimalText(s.cost_basis)}</span>
                </li>
              {/each}
            </ul>
          {:else}
            <Absent what="배분" reason={d.account_blank_reason} short={selShort} />
          {/if}
          <h3>리스크 예산(동결 1R)</h3>
          <RiskBudgetBar budget={d.risk_budget} by blank={d.account_blank_reason ?? d.blank_reason} />
          <div class="gaps"><GapFold gaps={gapsIn(d.gaps, 'P3')} label={gapLabel} /></div>
        </Section>
      </div>

      <!-- P4 보유 목록 -->
      <div class="p4">
        <Section id="pf-p4" title="보유 목록" meta={d.holdings ? { tone: 'muted', text: `보유 ${heldCount(d.holdings)}` } : null}>
          {#if d.holdings === null}
            <Absent what="보유" reason={d.account_blank_reason} short={selShort} />
          {:else if d.holdings.length === 0}
            <p class="blank">열린 포지션 없음</p>
          {:else}
            <div class="tbl-wrap">
              <table class="tbl">
                <thead><tr><th>종목</th><th>슬리브</th><th class="num">수량</th><th class="num">평단</th><th class="num">현재가</th><th class="num">원가</th><th class="num">평가 손익</th><th class="num">R</th><th class="num">비중</th>{#if (d.holdings ?? []).some((q) => q.x !== null)}<th class="num" use:tip={STOP_LINES.X.note}>무효선 X(종가 기준)</th>{/if}<th class="num" use:tip={STOP_LINES.H.note}>하드 손절 H(최초→현재)</th><th>시나리오</th></tr></thead>
                <tbody>
                  {#each d.holdings as h (h.position_id)}
                    {@const cur = markCell(h.valuation?.mark ?? null, now.ms)}
                    {@const raise = raiseCell(h)}
                    {@const sc = scenarioCell(h)}
                    <tr>
                      <td><button type="button" class="link nm" onclick={(e) => openPosition(h.position_id, e)}>{nameOf(h)}</button>{#if h.symbol}<span class="code mono">{h.symbol}</span>{/if}</td>
                      <td><Term domain="sleeve" code={h.sleeve} /></td>
                      <td class="num tnum">{decimalText(h.qty)}{#if notHeld(h)}<span class="sub" use:tip={notHeldNote(h).tip}>{notHeldNote(h).short}</span>{/if}</td>
                      <td class="num tnum" use:tip={notHeld(h) ? '체결 전 — 이 값은 진입 지정가(실제 평단 아님)' : null}>{decimalText(h.avg_price)}{#if notHeld(h)}<span class="sub">진입 지정가</span>{/if}</td>
                      <td class="num tnum" class:stale={cur.stale} use:tip={cur.tip}>{cur.text}</td>
                      <td class="num tnum">{decimalText(h.cost_basis)}</td>
                      <td class="num tnum dir-{decimalDirection(h.valuation?.unrealized_net ?? null)}" use:tip={h.valuation ? (h.valuation.blank_reason ?? `가정 청산 수수료 ${h.valuation.close_fee ?? '—'} 뺌`) : null}>{h.valuation?.unrealized_net ? decimalText(h.valuation.unrealized_net) : '—'}</td>
                      <td class="num tnum" use:tip={h.valuation?.r_blank_reason ?? null}>{rText(h.valuation?.r_multiple_bp ?? null) ?? '—'}</td>
                      <td class="num tnum" use:tip={'원가 기준 장부 안의 비중(서버 bp) — 평가 비중 아님'}>{shareText(h.share_bp)}</td>
                      {#if (d.holdings ?? []).some((q) => q.x !== null)}<td class="num tnum" use:tip={h.x === null ? h.x_blank_reason : null}>{h.x !== null ? decimalText(h.x) : '—'}</td>{/if}
                      <td class="num tnum">{h.initial_stop ? decimalText(h.initial_stop) : '—'} → {h.stop ? decimalText(h.stop) : '—'}{#if raise}<span class="sub" use:tip={raise.tip}>{raise.text}</span>{/if}</td>
                      <td class="mono dim" use:tip={sc.tip}>{sc.text}</td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
          {/if}
          <div class="gaps"><GapFold gaps={gapsIn(d.gaps, 'P4')} label={gapLabel} /></div>
        </Section>
      </div>

      <!-- P6 성과 귀속 — 집행 커널 원장(LotLedger)의 실현 손익 -->
      <div class="p6">
        <Section id="pf-p6" title="성과 귀속(실현)" meta={d.attribution ? { tone: d.attribution.reconciled === false ? 'crit' : d.attribution.reconciled === true ? 'ok' : 'muted', text: d.attribution.reconciled === true ? '원장 합계 = 계좌 실현' : d.attribution.reconciled === false ? '원장 합계 ≠ 계좌 실현' : '대조 안 함', tip: d.attribution.reconciled_blank_reason } : null}>
          {#if d.attribution}
            {@const at = d.attribution}
            {@const e = ends(at.by_instrument, 5)}
            {#if at.by_instrument.length === 0}
              <p class="blank">체결된 로트 없음</p>
            {:else}
              <h3>기여 상위</h3>
              <ul class="rank">
                {#each e.top as r (r.instrument_id)}
                  <li><span>{nameOf(r)}</span><span class="tnum dir-{decimalDirection(r.realized_pnl)}">{decimalText(r.realized_pnl)}</span><span class="dim">청산 {r.closed_lots} · 보유 {r.open_lots}</span></li>
                {/each}
              </ul>
              {#if e.bottom.length}
                <h3>기여 하위</h3>
                <ul class="rank">
                  {#each e.bottom as r (r.instrument_id)}
                    <li><span>{nameOf(r)}</span><span class="tnum dir-{decimalDirection(r.realized_pnl)}">{decimalText(r.realized_pnl)}</span><span class="dim">청산 {r.closed_lots} · 보유 {r.open_lots}</span></li>
                  {/each}
                </ul>
              {/if}
            {/if}
            <dl class="kv">
              <div><dt>원장 실현 합계</dt><dd class="tnum">{decimalText(at.ledger_realized_total)}</dd></div>
              <div><dt>계좌 누적 실현</dt><dd class="tnum">{decimalText(at.account_realized_pnl)}</dd></div>
              <div><dt>수수료(누적 · 보유분)</dt><dd class="tnum">{decimalText(at.accrued_fee)} · {decimalText(at.open_fee_basis)}</dd></div>
            </dl>
          {:else}
            <Absent what="성과 귀속" reason={d.account_blank_reason} short={selShort} />
          {/if}
          <div class="gaps"><GapFold gaps={gapsIn(d.gaps, 'P6')} label={gapLabel} /></div>
        </Section>
      </div>

      <!-- P5 운용 규율 — 러너가 가진 것은 배포된 전략 패키지뿐 -->
      <div class="p5">
        <Section id="pf-p5" title="운용 규율">
          {#if packages}
            {#if packages.members.length === 0}
              <p class="blank">배포된 전략 패키지 없음{packages.blank_reason ? ` — ${packages.blank_reason}` : ''}</p>
            {:else}
              <p class="sub">배포 개정 {packages.active_revision ?? '—'}</p>
              <ul class="rows">
                {#each packages.members as m (m.state_dir + m.strategy_id)}
                  <li><Term domain="strategy" code={m.strategy_id} /> <span class="dim">{m.version ?? `버전 — ${reasonText(packages.blank_reason)}`}</span> · <Term domain="deploymentState" code={m.runtime_state} /></li>
                {/each}
              </ul>
            {/if}
          {:else}
            <p class="blank">전략 패키지 — 러너 시스템 주제를 받는 중</p>
          {/if}
          <div class="gaps"><GapFold gaps={gapsIn(d.gaps, 'P5')} label={gapLabel} /></div>
        </Section>
      </div>

      <!-- Shadow 가상 장부 원문(계좌 페이지에서 이동) -->
      <div class="book">
        <TopicBody state={accountTopic} topic={market === 'KR' ? 'runtimeAccountKr' : 'runtimeAccountUs'}>
          {#snippet skeleton()}<SkLines lines={6} />{/snippet}
          {#snippet children(acc)}
            {@const ctl = controlLine(acc.data.control, acc.data.account_blank_reason)}
            <Section id="pf-book" title="Shadow 가상 장부 — 브로커 계좌 아님 · 주문 없음" meta={{ tone: ctl.tone, text: ctl.text, tip: ctl.tip }}>
              {#if acc.data.account}<p class="sub">계좌 {acc.data.account.account_id} · 개정 {acc.data.account.revision}</p>{/if}
              <ShadowBook d={acc.data} />
            </Section>
          {/snippet}
        </TopicBody>
      </div>
    </div>

    {#if d.row_defects.length}
      <details class="defects">
        <summary>러너 DB 에서 읽지 못한 행 {d.row_defects.length}건 제외</summary>
        <ul>{#each d.row_defects as x, i (i)}<li class="mono">{x.table} · {x.key} — {x.reason}</li>{/each}</ul>
      </details>
    {/if}
    <RowDefects defects={d.defects} />
    <p class="foot">원천 러너 기록 · 요청 때 읽음(계좌 스냅샷이 바뀌면 다시 읽음) · {env ? kstStamp(env.generated_at, now.minute) : '—'}</p>
  {/if}
</div>

<style>
  .pf {
    grid-template-columns: minmax(0, 1fr);
    display: grid;
    gap: var(--sp-24);
    min-width: 0;
  }

  .toggle {
    display: flex;
    gap: 6px;
  }

  .chip {
    font-size: var(--fs-13);
    color: var(--ink2);
    background: none;
    border: 1px solid var(--line);
    border-radius: 999px;
    padding: 4px 12px;
    cursor: pointer;
  }

  .chip[aria-pressed='true'] {
    color: var(--ink);
    border-color: var(--ink2);
  }

  .chip[aria-disabled='true'] {
    color: var(--ink3);
    cursor: not-allowed;
  }

  .p1 {
    grid-template-columns: minmax(0, 1fr);
    display: grid;
    gap: 10px;
  }

  .p1row {
    display: grid;
    grid-template-columns: 3.5em minmax(0, 1fr);
    column-gap: 16px;
    row-gap: 2px;
    align-items: baseline;
    opacity: 0.72;
  }

  .p1row.sel {
    opacity: 1;
  }

  .p1row .mk {
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink);
  }

  .p1row .src {
    grid-column: 2;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .src.tone-warn {
    color: var(--ink);
  }

  .readout {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 26px;
    margin: 0;
  }

  .readout div {
    display: grid;
    gap: 2px;
  }

  .readout dt,
  .kv dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .readout dd,
  .kv dd {
    margin: 0;
    font-size: var(--fs-15, var(--fs-14));
    color: var(--ink);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(12, minmax(0, 1fr));
    column-gap: var(--sp-24);
    row-gap: var(--sp-32);
  }

  .p2 {
    grid-column: span 7;
  }

  .p3 {
    grid-column: span 5;
  }

  .p4 {
    grid-column: span 8;
  }

  .p6 {
    grid-column: span 4;
  }

  .p5,
  .book {
    grid-column: span 12;
  }

  @media (max-width: 1100px) {
    .grid > div {
      grid-column: 1 / -1;
    }
  }

  .gaps {
    display: grid;
    gap: 2px;
    margin-top: 10px;
  }

  h3 {
    margin: 14px 0 6px;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink2);
  }

  .blank,
  .dim,
  .sub,
  .foot {
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .note.warn {
    font-size: var(--fs-14);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .combined {
    display: grid;
    gap: 2px;
    font-size: var(--fs-15);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .combined .why {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .stale,
  .readout dd.stale,
  .combined.stale {
    color: var(--ink);
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  .alloc {
    display: flex;
    flex-wrap: wrap;
    gap: 12px 20px;
    align-items: center;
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

  .arc-CASH {
    stroke: var(--ink3);
    background: var(--ink3);
  }

  .arc-RESERVED {
    stroke: var(--warn);
    background: var(--warn);
  }

  .arc-DEPLOYED {
    stroke: var(--ink);
    background: var(--ink);
  }

  .arc-OPEN_FEE_BASIS {
    stroke: var(--ink2);
    background: var(--ink2);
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

  .bars,
  .rank,
  .rows {
    display: grid;
    gap: 6px;
    padding: 0;
    margin: 0;
    list-style: none;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .bars li {
    display: grid;
    grid-template-columns: minmax(0, 9em) minmax(0, 1fr) auto;
    gap: 10px;
    align-items: center;
  }

  .bar {
    height: 4px;
    background: var(--line);
    border-radius: 2px;
    overflow: hidden;
  }

  .bar span {
    display: block;
    height: 100%;
    background: var(--ink2);
  }

  .rank li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    column-gap: 10px;
  }

  .rank li .dim {
    grid-column: 1 / -1;
    font-size: var(--fs-12);
  }

  .kv {
    display: grid;
    gap: 6px;
    margin: 14px 0 0;
  }

  .kv div {
    display: flex;
    justify-content: space-between;
    gap: 12px;
  }

  .tbl-wrap {
    overflow-x: auto;
  }

  .tbl {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-14);
  }

  .tbl th {
    padding: 0 8px 8px 0;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    text-align: left;
    white-space: nowrap;
  }

  .tbl td {
    padding: 8px 8px 8px 0;
    border-top: 1px solid var(--line);
    vertical-align: top;
    overflow-wrap: anywhere;
  }

  .tbl .num {
    text-align: right;
  }

  .link {
    padding: 0;
    background: none;
    border: 0;
    color: var(--ink);
    font: inherit;
    font-weight: 500;
    text-align: left;
    cursor: pointer;
  }

  .link:hover {
    text-decoration: underline;
  }

  .code {
    margin-left: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .defects {
    font-size: var(--fs-13);
    color: var(--ink3);
  }
</style>
