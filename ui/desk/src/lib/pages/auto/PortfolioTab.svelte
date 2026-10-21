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
  import ToggleChip from '../../widgets/ToggleChip.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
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
  import PortfolioRisk from './PortfolioRisk.svelte';
  import RiskBudgetBar from './RiskBudgetBar.svelte';
  import ShadowBook from './ShadowBook.svelte';
  import { bpText, rText } from '../../data/valuation';
  import { MARKET_WORD, absentShort, controlLine, donutArcs as arcs, decimalDirection, decimalText, heldCount, markCell, moneyText, sourceLine, notHeld, notHeldNote, raiseCell, scenarioCell } from './view';

  $effect(() => demandTopics('auto-portfolio', ['runtimeAccountKr', 'runtimeAccountUs', 'runtimeSystem']));

  /** 시장 = 자동매매 맨 위 한 곳의 선택(정보구조 v2) — 합산(서버 표시용 원화 환산)은 이 화면 안 켜고 끄는 칩. */
  let { market }: { market: RuntimeMarket } = $props();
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

</script>

<div class="pf" data-market={market}>
  <!-- 요약(맨 위) — 장부 판독: [국장 KRW · 미장 USD · 합산] + 고른 장부의 수 한 줄 -->
  <section class="p1" aria-label="장부 판독">
    <ToggleChip label="두 시장 합산(표시용)" pressed={showCombined} ontoggle={() => (showCombined = !showCombined)} />
    {#if showCombined}
      {#if combined}
        <dl class="readout" class:stale={combined.status !== 'LIVE'}>
          <div><dt>합산 NAV</dt><dd class="tnum">{combined.total ? `${decimalText(combined.total)}원` : '—'}</dd></div>
          <div><dt>국장 NAV</dt><dd class="tnum">{combined.kr_nav ? `${decimalText(combined.kr_nav)}원` : '—'}</dd></div>
          <div><dt>미장 NAV</dt><dd class="tnum">{combined.us_nav ? `${decimalText(combined.us_nav)} USD` : '—'}</dd></div>
        </dl>
        <span class="aside" use:tip={combined.blank_reason ?? combined.note}>환율 {combined.fx?.rate ? decimalText(combined.fx.rate) : '—'}{combined.fx?.as_of ? ` · ${kstStamp(combined.fx.as_of, now.minute)} 기준` : ''} · 표시용{combined.blank_reason ? ` · ${combined.blank_reason}` : ''}</span>
      {:else}
        <p class="why">합산 — 러너 계좌 모델을 받는 중(또는 세대 10 이전 모델)</p>
      {/if}
    {:else}
      <TopicBody state={accountTopic} topic={market === 'KR' ? 'runtimeAccountKr' : 'runtimeAccountUs'}>
        {#snippet skeleton()}<SkLines lines={1} />{/snippet}
        {#snippet children(acc)}
          {@const src = sourceLine(acc.data.runtime_source)}
          {#if acc.data.account}
            {@const a = acc.data.account}
            {@const v = acc.data.valuation}
            <dl class="readout">
              <div><dt>평가 NAV</dt><dd class="tnum" class:stale={v?.status === 'STALE'} use:tip={v?.blank_reason ?? null}>{v?.nav_mark ? moneyText(v.nav_mark, a.currency) : '—'}</dd></div>
              <div><dt>평가 손익</dt><dd class="tnum dir-{decimalDirection(v?.unrealized_net ?? null)}" class:stale={v?.status === 'STALE'} use:tip={v?.blank_reason ?? '청산 수수료 뺌'}>{v?.unrealized_net ? moneyText(v.unrealized_net, a.currency) : '—'}{v && v.unrealized_net_bp_of_book !== null ? ` · ${bpText(v.unrealized_net_bp_of_book)}` : ''}</dd></div>
              <div><dt>누적 실현</dt><dd class="tnum dir-{decimalDirection(a.realized_pnl)}">{moneyText(a.realized_pnl, a.currency)}</dd></div>
              <div><dt>현금</dt><dd class="tnum">{moneyText(a.cash, a.currency)}</dd></div>
              <div><dt>예약</dt><dd class="tnum">{moneyText(a.reserved, a.currency)}</dd></div>
              <div><dt>투입(원가)</dt><dd class="tnum">{moneyText(a.deployed, a.currency)}</dd></div>
              <div><dt>수수료 누적 · 보유분</dt><dd class="tnum">{moneyText(a.accrued_fee, a.currency)} · {moneyText(a.open_fee_basis, a.currency)}</dd></div>
              <div><dt>로트</dt><dd class="tnum">{acc.data.lots?.length ?? '—'}</dd></div>
              <div><dt>시작</dt><dd class="tnum">{moneyText(a.opening, a.currency)}</dd></div>
            </dl>
            {#if src.tone !== 'ok'}<span class="aside" use:tip={src.tip}>{src.text}</span>{/if}
          {:else}
            <Absent what="Shadow 계좌" reason={[acc.data.account_blank_reason, `원천 ${src.text}`].filter(Boolean).join(' · ')} short={absentShort(acc.data.runtime_source)} />
          {/if}
        {/snippet}
      </TopicBody>
    {/if}
  </section>
  {#if d}<GapFold gaps={gapsIn(d.gaps, 'P1')} label={gapLabel} />{/if}

  {#if error && d === null}
    <ErrorState {error} pending={loading} onretry={load} />
  {:else if d === null}
    <SkLines lines={10} />
  {:else}
    {#if d.blank_reason}<p class="note warn">{MARKET_WORD[market]} 포트폴리오 — {d.blank_reason}</p>{/if}
    {#if error}<ErrorState {error} pending={loading} onretry={load} compact />{/if}
    <div class="grid">
      <!-- P2 자산 곡선 — 세션 마감 NAV, 봉인 세션 장부는 접어 둔다 -->
      <div class="p2">
        <Section dense id="pf-p2" title="자산 곡선" meta={d.sessions ? { tone: 'muted', text: `${MARKET_WORD[market]} · 세션 ${d.sessions.total_count} · 봉인 ${d.sessions.sealed_in_rows}` } : null}>
          <NavCurve nav={d.nav_history} sessionDates={(d.sessions?.rows ?? []).map((r) => r.session).filter((x): x is string => x !== null)} currency={d.account?.currency ?? null} />
          {#if d.sessions}
            {@const series = sealedSeries(d.sessions.rows)}
            <details class="fold">
              <summary>봉인 세션 장부{#if d.sessions.drawdown && d.sessions.drawdown.max_drawdown !== null} · 최대 낙폭 {decimalText(d.sessions.drawdown.max_drawdown)}{d.sessions.drawdown.max_drawdown_bp !== null ? ` · ${bpText(-d.sessions.drawdown.max_drawdown_bp)}` : ''}{/if}</summary>
              {#if series.length >= 2}<Sparkline points={series} height={48} label="봉인 세션 원가 기준 장부" />{/if}
              {#if d.sessions.drawdown}
                {@const dd = d.sessions.drawdown}
                <p class="sub" use:tip={dd.peak_run_id ? `고점 ${dd.peak_run_id} → 저점 ${dd.trough_run_id ?? '—'}` : null}>최대 낙폭(봉인 장부 · 원가 기준) · 세션 {dd.points}{dd.blank_reason ? ` · ${dd.blank_reason}` : ''}</p>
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
            </details>
          {:else}
            <Absent what="세션 장부" reason={d.account_blank_reason} short={selShort} />
          {/if}
          <GapFold gaps={gapsIn(d.gaps, 'P2')} label={gapLabel} />
        </Section>
      </div>

      <!-- P3 배분 · 위험 예산 -->
      <div class="p3">
        <Section dense id="pf-p3" title="배분 · 위험 예산" meta={d.allocation ? { tone: d.allocation.sleeves_match_deployed ? 'muted' : 'warn', text: d.allocation.sleeves_match_deployed ? '원가 기준' : '슬리브 원가 ≠ 투입 원가' } : null}>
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
                  <li><span class="sw arc-{c.key}" aria-hidden="true"></span><Term domain="bookComponent" code={c.key} /> <span class="tnum">{shareText(c.share_bp)}</span></li>
                {/each}
              </ul>
            </div>
            {#if al.by_sleeve.length}
              <div class="tbl-wrap">
                <table class="tbl sleeves">
                  <thead><tr><th>슬리브</th><th class="num">건</th><th class="num">비중</th><th class="num">원가</th></tr></thead>
                  <tbody>
                    {#each al.by_sleeve as s (s.sleeve)}
                      <tr>
                        <td><Term domain="sleeve" code={s.sleeve} /></td>
                        <td class="num tnum">{s.positions}</td>
                        <td class="num"><span class="mbar" aria-hidden="true"><span style:width="{(s.share_bp ?? 0) / 100}%"></span></span><span class="tnum">{shareText(s.share_bp)}</span></td>
                        <td class="num tnum">{decimalText(s.cost_basis)}</td>
                      </tr>
                    {/each}
                  </tbody>
                </table>
              </div>
            {/if}
          {:else}
            <Absent what="배분" reason={d.account_blank_reason} short={selShort} />
          {/if}
          <div class="rb"><RiskBudgetBar budget={d.risk_budget} compact blank={d.account_blank_reason ?? d.blank_reason} /></div>
          <ContractGap field="슬리브별 목표 비중 · 하루 손실 한도 사용" reason="ui.runtime_portfolio.v1 allocation 에 슬리브 목표 · 하루 손실 한도 칸 없음 — 시안 배분 표 '목표' 열" compact />
          <GapFold gaps={gapsIn(d.gaps, 'P3')} label={gapLabel} />
        </Section>
      </div>

      <!-- 포트 위험(DESK-1018 C3) — 섹터 노출 · 베타 · 상관 · 오늘 손익, 서버 계산 그대로 -->
      <div class="prisk"><PortfolioRisk {market} {trigger} short={selShort} /></div>

      <!-- P4 보유 -->
      <div class="p4">
        <Section dense id="pf-p4" title={`보유${d.holdings ? ` ${heldCount(d.holdings)}` : ''}`} meta={{ tone: 'muted', text: MARKET_WORD[market] }}>
          {#if d.holdings === null}
            <Absent what="보유" reason={d.account_blank_reason} short={selShort} />
          {:else if d.holdings.length === 0}
            <p class="blank">열린 포지션 없음</p>
          {:else}
            <div class="tbl-wrap">
              <table class="tbl m-stack">
                <thead><tr><th>이름</th><th>슬리브</th><th>셋업</th><th class="num">수량</th><th class="num">평단</th><th class="num">현재가</th><th class="num">원가</th><th class="num">손익</th><th class="num">R</th><th class="num">비중</th>{#if (d.holdings ?? []).some((q) => q.x !== null)}<th class="num" use:tip={STOP_LINES.X.note}>X 무효</th>{/if}<th class="num" use:tip={STOP_LINES.H.note}>H 손절</th></tr></thead>
                <tbody>
                  {#each d.holdings as h (h.position_id)}
                    {@const cur = markCell(h.valuation?.mark ?? null, now.ms)}
                    {@const raise = raiseCell(h)}
                    {@const sc = scenarioCell(h)}
                    <tr>
                      <td><button type="button" class="link nm" onclick={(e) => openPosition(h.position_id, e)}>{nameOf(h)}</button>{#if h.symbol}<span class="code mono">{h.symbol}</span>{/if}</td>
                      <td><Term domain="sleeve" code={h.sleeve} /></td>
                      <td class="mono dim" use:tip={sc.tip}>{sc.text}</td>
                      <td class="num tnum" data-l="수량">{decimalText(h.qty)}{#if notHeld(h)}<span class="sub" use:tip={notHeldNote(h).tip}>{notHeldNote(h).short}</span>{/if}</td>
                      <td class="num tnum" data-l="평단" use:tip={notHeld(h) ? '체결 전 — 이 값은 진입 지정가(실제 평단 아님)' : null}>{decimalText(h.avg_price)}{#if notHeld(h)}<span class="sub">진입 지정가</span>{/if}</td>
                      <td class="num tnum" data-l="현재가" class:stale={cur.stale} use:tip={cur.tip}>{cur.text}</td>
                      <td class="num tnum" data-l="원가">{decimalText(h.cost_basis)}</td>
                      <td class="num tnum dir-{decimalDirection(h.valuation?.unrealized_net ?? null)}" data-l="손익" use:tip={h.valuation ? (h.valuation.blank_reason ?? `가정 청산 수수료 ${h.valuation.close_fee ?? '—'} 뺌`) : null}>{h.valuation?.unrealized_net ? decimalText(h.valuation.unrealized_net) : '—'}</td>
                      <td class="num tnum" data-l="R" use:tip={h.valuation?.r_blank_reason ?? null}>{rText(h.valuation?.r_multiple_bp ?? null) ?? '—'}</td>
                      <td class="num tnum" data-l="비중" use:tip={'원가 기준 장부 안의 비중(서버 bp) — 평가 비중 아님'}>{shareText(h.share_bp)}</td>
                      {#if (d.holdings ?? []).some((q) => q.x !== null)}<td class="num tnum" data-l="X 무효" use:tip={h.x === null ? h.x_blank_reason : null}>{h.x !== null ? decimalText(h.x) : '—'}</td>{/if}
                      <td class="num tnum" data-l="H 손절">{h.initial_stop ? decimalText(h.initial_stop) : '—'} → {h.stop ? decimalText(h.stop) : '—'}{#if raise}<span class="sub" use:tip={raise.tip}>{raise.text}</span>{/if}</td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
          {/if}
          <GapFold gaps={gapsIn(d.gaps, 'P4')} label={gapLabel} />
        </Section>
      </div>

      <!-- P6 성과 귀속 — 집행 커널 원장(LotLedger)의 실현 손익, 0 기준 양방향 막대(위치만 — 값은 서버) -->
      <div class="p6">
        <Section dense id="pf-p6" title="성과 귀속" meta={d.attribution ? { tone: d.attribution.reconciled === false ? 'crit' : d.attribution.reconciled === true ? 'ok' : 'muted', text: d.attribution.reconciled === true ? '실현 · 원장 = 계좌' : d.attribution.reconciled === false ? '실현 · 원장 ≠ 계좌' : '실현 · 대조 안 함', tip: d.attribution.reconciled_blank_reason } : null}>
          {#if d.attribution}
            {@const at = d.attribution}
            {@const e = ends(at.by_instrument, 5)}
            {@const all = [...e.top, ...e.bottom]}
            {@const peak = Math.max(1, ...all.map((r) => Math.abs(Number(r.realized_pnl)) || 0))}
            {#if at.by_instrument.length === 0}
              <p class="blank">체결된 로트 없음</p>
            {:else}
              <ul class="attr">
                {#each all as r (r.instrument_id)}
                  {@const v = Number(r.realized_pnl) || 0}
                  <li use:tip={`청산 ${r.closed_lots} · 보유 ${r.open_lots}`}>
                    <span class="an">{nameOf(r)}</span>
                    <span class="neg" aria-hidden="true"><span style:width="{v < 0 ? (Math.abs(v) / peak) * 100 : 0}%"></span></span>
                    <span class="pos" aria-hidden="true"><span style:width="{v > 0 ? (v / peak) * 100 : 0}%"></span></span>
                    <span class="av tnum dir-{decimalDirection(r.realized_pnl)}">{decimalText(r.realized_pnl)}</span>
                  </li>
                {/each}
              </ul>
            {/if}
            <dl class="kv">
              <div><dt>원장 실현 합계</dt><dd class="tnum">{decimalText(at.ledger_realized_total)}</dd></div>
              <div><dt>계좌 누적 실현</dt><dd class="tnum">{decimalText(at.account_realized_pnl)}</dd></div>
              <div><dt>수수료 누적 · 보유분</dt><dd class="tnum">{decimalText(at.accrued_fee)} · {decimalText(at.open_fee_basis)}</dd></div>
            </dl>
          {:else}
            <Absent what="성과 귀속" reason={d.account_blank_reason} short={selShort} />
          {/if}
          <GapFold gaps={gapsIn(d.gaps, 'P6')} label={gapLabel} />
        </Section>
      </div>

      <!-- P5 배포된 전략 패키지 — 운용 규율 표(규칙 · 한도 · 지금 · 판정)는 러너가 게시하지 않아 계약 공백 목록에만(FIX-1021 B6) -->
      <div class="p5">
        <Section dense id="pf-p5" title="배포된 전략 패키지" meta={packages ? { tone: 'muted', text: `배포 개정 ${packages.active_revision ?? '—'}` } : null}>
          <ContractGap field="운용 규율 표(규칙 · 한도 · 지금 · 판정)" reason="러너가 규율 한도 대비 지금 값을 게시하지 않음 — 배포된 전략 패키지 목록만 있음" compact />
          {#if packages}
            {#if packages.members.length === 0}
              <p class="blank">배포된 전략 패키지 없음{packages.blank_reason ? ` — ${packages.blank_reason}` : ''}</p>
            {:else}
              <div class="tbl-wrap">
                <table class="tbl">
                  <thead><tr><th>전략 패키지</th><th>버전</th><th>상태</th></tr></thead>
                  <tbody>
                    {#each packages.members as m (m.state_dir + m.strategy_id)}
                      <tr><td><Term domain="strategy" code={m.strategy_id} /></td><td class="mono dim">{m.version ?? `— ${reasonText(packages.blank_reason)}`}</td><td><Term domain="deploymentState" code={m.runtime_state} /></td></tr>
                    {/each}
                  </tbody>
                </table>
              </div>
            {/if}
          {:else}
            <p class="blank">전략 패키지 — 러너 시스템 주제를 받는 중</p>
          {/if}
          <GapFold gaps={gapsIn(d.gaps, 'P5')} label={gapLabel} />
        </Section>
      </div>

      <!-- Shadow 가상 장부 원문(계좌 페이지에서 이동) -->
      <div class="book">
        <TopicBody state={accountTopic} topic={market === 'KR' ? 'runtimeAccountKr' : 'runtimeAccountUs'}>
          {#snippet skeleton()}<SkLines lines={6} />{/snippet}
          {#snippet children(acc)}
            {@const ctl = controlLine(acc.data.control, acc.data.account_blank_reason)}
            <Section dense id="pf-book" title="Shadow 장부" meta={{ tone: ctl.tone, text: `${acc.data.account ? `${acc.data.account.account_id} · 개정 ${acc.data.account.revision} · ` : ''}${ctl.text}`, tip: ctl.tip }}>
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
    <p class="foot">러너 기록 · 요청 때 읽음 · {env ? kstStamp(env.generated_at, now.minute) : '—'}</p>
  {/if}
</div>

<style>
  .pf {
    grid-template-columns: minmax(0, 1fr);
    display: grid;
    gap: var(--sp-12);
    min-width: 0;
  }

  /* ── 장부 판독(맨 위 한 줄) ── */
  .p1 {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: 8px 32px;
    padding-bottom: 10px;
    border-bottom: 1px solid var(--line);
  }

  .readout {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 28px;
    margin: 0;
  }

  .readout div {
    display: grid;
    gap: 1px;
  }

  .readout dt,
  .kv dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .readout dd {
    margin: 0;
    font: 600 var(--fs-16) / 1.25 var(--f-mono);
    color: var(--ink);
  }

  .aside {
    margin-left: auto;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .why {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(12, minmax(0, 1fr));
    gap: 18px 28px;
  }

  .p2,
  .p4,
  .book {
    grid-column: span 8;
  }

  .p3,
  .p6,
  .p5 {
    grid-column: span 4;
  }

  .prisk {
    grid-column: span 12;
  }

  @media (max-width: 1100px) {
    .grid > div {
      grid-column: 1 / -1;
    }
  }

  .fold {
    margin-top: 8px;
    font-size: var(--fs-13);
  }

  .fold summary {
    cursor: pointer;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .blank,
  .dim,
  .sub,
  .foot {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .sub {
    display: block;
  }

  .note.warn {
    font-size: var(--fs-13);
    color: var(--warn);
    overflow-wrap: anywhere;
  }

  .stale,
  .readout dd.stale,
  .readout.stale dd {
    color: var(--ink3);
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  /* ── 배분 ── */
  .alloc {
    display: flex;
    flex-wrap: wrap;
    gap: 10px 16px;
    align-items: center;
  }

  .donut {
    width: 112px;
    height: 112px;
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
    gap: 3px;
    padding: 0;
    margin: 0;
    list-style: none;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .sw {
    display: inline-block;
    width: 9px;
    height: 9px;
    margin-right: 6px;
    border-radius: 2px;
  }

  .sleeves {
    margin-top: 8px;
  }

  .mbar {
    display: inline-block;
    width: 48px;
    height: 4px;
    margin-right: 6px;
    vertical-align: middle;
    background: var(--s3);
    border-radius: 2px;
    overflow: hidden;
  }

  .mbar span {
    display: block;
    height: 100%;
    background: var(--ink2);
  }

  .rb {
    margin-top: 10px;
  }

  /* ── 성과 귀속 — 0 기준 양방향 막대 ── */
  .attr {
    display: grid;
    gap: 4px;
    padding: 0;
    margin: 0;
    list-style: none;
    font-size: var(--fs-12);
  }

  .attr li {
    display: grid;
    grid-template-columns: minmax(0, 7em) 1fr 1fr minmax(0, 7em);
    align-items: center;
    gap: 6px;
  }

  .an {
    overflow-wrap: anywhere;
  }

  .neg {
    display: flex;
    justify-content: flex-end;
  }

  .pos {
    display: flex;
    border-left: 1px solid var(--line2);
  }

  .neg span,
  .pos span {
    display: block;
    height: 8px;
  }

  .neg span {
    background: var(--down);
  }

  .pos span {
    background: var(--up);
  }

  .av {
    font-family: var(--f-mono);
    text-align: right;
  }

  .kv {
    display: grid;
    gap: 2px;
    margin: 10px 0 0;
  }

  .kv div {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 3px 0;
    border-bottom: 1px solid var(--line);
  }

  .kv dd {
    margin: 0;
    font: var(--fs-12) var(--f-mono);
    color: var(--ink);
  }

  /* ── 표(시안 밀도) ── */
  .tbl-wrap {
    overflow-x: auto;
  }

  .tbl {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-13);
  }

  .tbl th {
    padding: 6px 10px 6px 0;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    text-align: left;
    white-space: nowrap;
    border-bottom: 1px solid var(--line);
  }

  .tbl td {
    padding: 6px 10px 6px 0;
    border-bottom: 1px solid var(--line);
    vertical-align: middle;
    overflow-wrap: anywhere;
  }

  .tbl .num {
    text-align: right;
    white-space: nowrap;
    font-family: var(--f-mono);
  }

  .link {
    padding: 0;
    background: none;
    border: 0;
    color: var(--ink);
    font: inherit;
    font-weight: 600;
    text-align: left;
    cursor: pointer;
  }

  .link:hover {
    text-decoration: underline;
    text-decoration-color: var(--line2);
    text-underline-offset: 3px;
  }

  .code {
    margin-left: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .defects {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  @media (max-width: 760px) {
    .p1 {
      gap: 8px 16px;
    }

    .readout {
      display: grid;
      grid-template-columns: repeat(3, minmax(0, 1fr));
      gap: 8px 12px;
    }

    .readout dd {
      font-size: var(--fs-14);
    }

    .aside {
      margin-left: 0;
    }
  }
</style>
