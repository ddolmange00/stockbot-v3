<script lang="ts">
  /**
   * 자동매매 · 포트폴리오 › 모의투자 — plan/UI.md §5.2 P1–P6, 원천 §18 `ui.runtime_portfolio.v1`(요청 때 읽음) + §16
   * `ui.runtime_account.v1`(시장의 기본 계좌 = 배포가 선언한 모의 계좌, 정민님 2026-10-21 — Shadow 계좌 없음) + `ui.runtime_health.v1`
   * (전략 패키지). 장부 원문 · 브로커 쪽은 아래 PaperTab 이 같은 계좌로 그린다. 통화는 시장별로 — [합산]은 서버의 표시용 원화 환산(`combined`, 시장 띠의 USD/KRW,
   * 사이징에 쓰지 않음)을 그대로 보인다. 평가 NAV·평가 손익·R 은 러너 표시 평가(세대 10), 세션 곡선의 최대 낙폭은 집행 커널
   * 함수 값이다. 러너가 게시하지 않는 값은 서버가 칸(zone)까지 정해 보낸 공백 줄로만 말한다. 계좌 주제의 스냅샷이 바뀌면 다시
   * 읽는다(폴링 없음).
   * 보유 · 주문은 계좌마다 표 하나(정민님 10-22 — 셋으로 나뉘어 같은 종목을 되풀이하던 보유 · 보유 로트 · 보유별 강약을 합침): 로트 한 줄에
   * 러너 장부(`ui.runtime_portfolio.v1`) · 종목 강약(`ui.portfolio_risk.v1`) · 다음 주문과 진입까지 거리(`ui.scenario_board.v1?rows=LOT`)를
   * 잇는다(`holdings.ts`). 세 답은 같은 계기로 한 번씩 읽고, 포트 위험 패널은 같은 답의 포트 전체 칸만 그린다.
   */
  import { demandTopics, desk, exposeLive, requestRuntime } from '../../data/client.svelte';
  import type { FetchError } from '../../data/protocol';
  import type { RuntimeMarket, RuntimePortfolioEnvelope } from '../../data/runtime';
  import type { PortfolioRiskEnvelope } from '../../data/portfolioRisk';
  import type { ScenarioBoardEnvelope } from '../../data/scenarioBoard';
  import { describeError } from '../../data/protocol';
  import { kstStamp } from '../../format';
  import { reasonText } from '../../blank';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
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
  import { bpText } from '../../data/valuation';
  import { holdingLines, holdingsHead, type HoldingLine } from './holdings';
  import { MARKET_WORD, absentShort, donutArcs as arcs, decimalDirection, decimalText, moneyText, sourceLine } from './view';

  $effect(() => demandTopics('auto-portfolio', ['runtimeAccountKr', 'runtimeAccountUs', 'runtimeSystem']));

  /** 시장 = 자동매매 맨 위 한 곳의 선택(정보구조 v2) — 합산(서버 표시용 원화 환산)은 이 화면 안 켜고 끄는 칩. */
  let { market }: { market: RuntimeMarket } = $props();
  let showCombined = $state(false);
  /** 서버의 표시용 합산(두 시장 계좌 모델에 같은 값이 실린다 — 국장 쪽을 읽는다). */
  const combined = $derived(desk.runtimeAccountKr.env?.data.combined ?? desk.runtimeAccountUs.env?.data.combined ?? null);
  /** 보이는 동안 포트폴리오를 다시 읽는 주기. */
  const PORTFOLIO_REFRESH_MS = 30_000;
  let env = $state.raw<RuntimePortfolioEnvelope | null>(null);
  let error = $state<FetchError | null>(null);
  let loading = $state(false);
  let seq = 0;

  const accountTopic = $derived(market === 'KR' ? desk.runtimeAccountKr : desk.runtimeAccountUs);
  /** 다시 읽는 계기 = 시장 선택 · 그 시장 기본(모의) 계좌 주제의 새 스냅샷(체결·예약이 바뀌면 바뀐다). */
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

  // 포트 위험(종목 강약 · 섹터 · 상관)과 시나리오 보드의 로트(다음 주문 · 진입까지 거리) — 같은 계기로 한 번씩.
  let risk = $state.raw<PortfolioRiskEnvelope | null>(null);
  let riskError = $state<FetchError | null>(null);
  let riskSeq = 0;
  function loadRisk() {
    const mine = ++riskSeq;
    void requestRuntime({ kind: 'portfolioRisk', market }).then((outcome) => {
      if (mine !== riskSeq) return;
      if (outcome.kind === 'error') {
        riskError = outcome.error;
        return;
      }
      riskError = null;
      if (outcome.env.schema === 'ui.portfolio_risk.v1') risk = outcome.env;
    });
  }
  let board = $state.raw<ScenarioBoardEnvelope | null>(null);
  let boardError = $state<FetchError | null>(null);
  let boardSeq = 0;
  function loadBoard() {
    const mine = ++boardSeq;
    void requestRuntime({ kind: 'scenarioBoard', market, rows: 'LOT' }).then((outcome) => {
      if (mine !== boardSeq) return;
      if (outcome.kind === 'error') {
        boardError = outcome.error;
        return;
      }
      boardError = null;
      if (outcome.env.schema === 'ui.scenario_board.v1') board = outcome.env;
    });
  }

  $effect(() => {
    void trigger;
    load();
    loadRisk();
    loadBoard();
  });

  const d = $derived(env !== null && env.data.market === market ? env.data : null);
  const riskData = $derived(risk !== null && risk.data.market === market ? risk.data : null);
  const boardData = $derived(board !== null && board.data.market === market ? board.data : null);
  /** 보유 · 주문 한 표의 줄(로트 한 줄 — 보유 먼저 평가 비중 큰 순, 체결 전 로트 뒤). */
  const lines = $derived(
    d?.holdings
      ? holdingLines(
          d.holdings,
          riskData,
          boardData,
          {
            risk: riskError ? `포트 위험을 읽지 못함 — ${describeError(riskError)}` : null,
            board: boardError ? `시나리오 보드를 읽지 못함 — ${describeError(boardError)}` : null,
          },
          now.ms,
        )
      : [],
  );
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

  /** 줄을 누르면 포지션 창(시나리오 · 분할매수 · 익절 · 손절 · 무효화 · 차트 · 종목 분석 — 정민님 10-22). */
  function openPosition(l: HoldingLine, event: Event) {
    overlays.open(
      'modal',
      { type: 'holding', market, id: l.positionId, symbol: l.code, name: l.name, broker: l.broker, brokerWhy: l.brokerWhy },
      { returnFocus: event.currentTarget as HTMLElement },
    );
  }
  /** 증권사 잔고 기준인 보유 줄 수 — 표 머리 한 줄. */
  const brokerShown = $derived(lines.filter((l) => l.held && l.source === 'broker').length);
  const brokerHead = $derived.by(() => {
    const bh = d?.broker_holdings ?? null;
    const held = lines.filter((l) => l.held).length;
    if (held === 0) return null;
    if (bh === null) return { text: '평단 · 손익 = 러너 장부', tip: '서버가 증권사 잔고 행을 싣지 않음 — 옛 서버' };
    if (bh.status !== 'READY') return { text: '평단 · 손익 = 러너 장부', tip: `증권사 잔고 — ${bh.blank_reason ?? bh.status}` };
    return {
      text: brokerShown === held ? '평단 · 손익 = 증권사 잔고' : `증권사 잔고 ${brokerShown}/${held}`,
      tip: `${bh.source_tr ?? '잔고 조회'}${bh.as_of ? ` · ${kstStamp(bh.as_of, now.minute)} 조회` : ''} — 러너 장부 값은 각 칸 툴팁`,
    };
  });

  /**
   * 맨 위 장부 판독의 계좌 · 평가 — 아래 보유 · 주문 줄과 같은 답(요청해 읽은 포트폴리오)의 것을 먼저 쓴다. 계좌 주제는 다시 읽는 계기일 뿐:
   * 2026-10-23 합계는 주제의 14:48 평가, 줄은 14:55 포트폴리오 답이라 보유 평가액 · 평가손익이 줄 합과 어긋났다. 포트폴리오 답이 아직 없거나
   * 그 계좌가 비었으면 주제 값.
   */
  function sameBook<A, V>(account: A, valuation: V): { account: A; valuation: V } {
    if (d?.account) return { account: d.account as A, valuation: d.valuation as V };
    return { account, valuation };
  }

  // 평가는 러너가 틱마다 다시 게시하지만 계좌 주제의 스냅샷은 서버가 바쁘면 늦는다 — 보이는 동안 30초마다 포트폴리오를 다시 읽는다.
  $effect(() => {
    void market;
    const timer = setInterval(() => {
      if (document.visibilityState === 'visible' && !loading) load();
    }, PORTFOLIO_REFRESH_MS);
    return () => clearInterval(timer);
  });

  /** 금액 글자 — 원화는 원 단위, 미장은 소수 둘째 자리(글자만 — 값은 서버 그대로). */
  function amt(v: string, currency: string | null): string {
    const n = Number(v);
    if (!Number.isFinite(n)) return moneyText(v, currency);
    const krw = currency === 'KRW';
    const body = Math.abs(n).toLocaleString('ko-KR', { minimumFractionDigits: krw ? 0 : 2, maximumFractionDigits: krw ? 0 : 2 });
    return `${n < 0 ? '−' : ''}${body}${krw ? '원' : ` ${currency ?? ''}`.trimEnd()}`;
  }
  function signedAmt(v: string, currency: string | null): string {
    return `${decimalDirection(v) === 'up' ? '+' : ''}${amt(v, currency)}`;
  }
  /** 시작 시드 대비 누적 수익률 — (평가 자산 − 시드) ÷ 시드, 두 서버 값의 비. */
  function seedReturn(nav: string | null, opening: string): { text: string; dir: string | null } {
    const n = nav === null ? NaN : Number(nav);
    const o = Number(opening);
    if (!Number.isFinite(n) || !Number.isFinite(o) || o === 0) return { text: '—', dir: null };
    const r = ((n - o) / o) * 100;
    return { text: `${r > 0 ? '+' : r < 0 ? '−' : ''}${Math.abs(r).toFixed(2)}%`, dir: r > 0 ? 'up' : r < 0 ? 'down' : 'flat' };
  }
  /** 보유 평가손익 ÷ 보유 원가(투입). */
  function heldReturn(net: string | null, deployed: string): string | null {
    const n = net === null ? NaN : Number(net);
    const c = Number(deployed);
    if (!Number.isFinite(n) || !Number.isFinite(c) || c === 0) return null;
    const r = (n / c) * 100;
    return `${r > 0 ? '+' : r < 0 ? '−' : ''}${Math.abs(r).toFixed(2)}%`;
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
            {@const b = sameBook(acc.data.account, acc.data.valuation)}
            {@const a = b.account}
            {@const v = b.valuation}
            {@const nav = v?.nav_after_close_fees ?? null}
            {@const ret = seedReturn(nav, a.opening)}
            {@const held = heldReturn(v?.unrealized_net ?? null, a.deployed)}
            <div class="seed" class:stale={v?.status === 'STALE'}>
              <dl class="hl">
                <div><dt use:tip={'현금 + 걸린 주문 + 보유 평가액 − 팔 때 낼 수수료(가정) = 시작 시드 + 누적 실현 + 보유 평가손익'}>평가 자산</dt><dd class="tnum big">{nav ? amt(nav, a.currency) : '—'}</dd></div>
                <div><dt use:tip={'(평가 자산 − 시작 시드) ÷ 시작 시드'}>시작 시드 대비 누적 수익률</dt><dd class="tnum big dir-{ret.dir}">{ret.text}</dd></div>
                <div><dt>시작 시드</dt><dd class="tnum">{amt(a.opening, a.currency)}</dd></div>
              </dl>
              <dl class="parts">
                <div><dt>현금</dt><dd class="tnum">{amt(a.cash, a.currency)}</dd></div>
                <div><dt use:tip={'걸려 있는 매수 주문에 묶인 금액(브로커 접수 · 확정 예약) — 주문 내역은 보유 · 주문 표에서 그 줄을 누르면'}>걸린 주문</dt><dd class="tnum">{amt(a.reserved, a.currency)}</dd></div>
                <div><dt use:tip={'보유 로트의 기준가 × 수량 합 — 밑 = 산 값(원가)'}>보유 평가액 · {v?.lots ?? '—'}종목</dt><dd class="tnum">{v?.market_value ? amt(v.market_value, a.currency) : '—'}<span class="sub">원가 {amt(a.deployed, a.currency)}</span></dd></div>
                <div><dt use:tip={'보유 로트 평가손익 합 — 진입 수수료 · 가정 청산 수수료 뺌, % = 보유 원가 대비'}>보유 평가손익</dt><dd class="tnum dir-{decimalDirection(v?.unrealized_net ?? null)}">{v?.unrealized_net ? signedAmt(v.unrealized_net, a.currency) : '—'}{#if held}<span class="sub">{held}</span>{/if}</dd></div>
                <div><dt use:tip={'청산된 로트의 손익 누계(수수료 · 세금 뺌)'}>누적 실현 손익</dt><dd class="tnum dir-{decimalDirection(a.realized_pnl)}">{signedAmt(a.realized_pnl, a.currency)}</dd></div>
                <div><dt use:tip={'지금까지 낸 수수료 · 세금 누계'}>누적 수수료</dt><dd class="tnum">{amt(a.accrued_fee, a.currency)}</dd></div>
              </dl>
              <p class="eq tnum">시작 시드 {amt(a.opening, a.currency)} + 누적 실현 {signedAmt(a.realized_pnl, a.currency)} + 보유 평가손익 {v?.unrealized_net ? signedAmt(v.unrealized_net, a.currency) : '—'} = 평가 자산 {nav ? amt(nav, a.currency) : '—'}</p>
              <p class="eq tnum">현금 {amt(a.cash, a.currency)} + 걸린 주문 {amt(a.reserved, a.currency)} + 보유 평가 {v?.market_value ? amt(v.market_value, a.currency) : '—'} − 팔 때 수수료(가정) {v?.close_fees ? amt(v.close_fees, a.currency) : '—'} = 평가 자산 {nav ? amt(nav, a.currency) : '—'}{#if v?.published_at} · 평가 {kstStamp(v.published_at, now.minute)}{/if}{#if v?.status === 'STALE'} · <span use:tip={v.blank_reason}>기준가 지연 있음</span>{/if}</p>
            </div>
            {#if src.tone !== 'ok'}<span class="aside" use:tip={src.tip}>{src.text}</span>{/if}
          {:else}
            <Absent what="기본(모의) 계좌" reason={[acc.data.account_blank_reason, `원천 ${src.text}`].filter(Boolean).join(' · ')} short={absentShort(acc.data.runtime_source)} />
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
    <!-- 보유 · 주문 — 계좌마다 표 하나(로트 한 줄, holdings.ts). 체결 전 로트는 손익 칸 대신 진입까지 거리. -->
    <section class="p4" aria-label="보유 · 주문">
      <Section dense id="pf-p4" title="보유 · 주문" meta={{ tone: 'muted', text: `${MARKET_WORD[market]}${d.holdings ? ` · ${holdingsHead(lines)}` : ''}` }}>
        {#if d.holdings === null}
          <Absent what="보유" reason={d.account_blank_reason} short={selShort} />
        {:else if lines.length === 0}
          <p class="blank">보유 · 걸린 진입 주문 없음</p>
        {:else}
          {#if brokerHead}<p class="src-line" use:tip={brokerHead.tip}>{brokerHead.text}</p>{/if}
          <!-- 폰 = 토스식 목록(정민님 10-22): 왼쪽 종목 · 수량, 오른쪽 평가금 · 손익(%). 누르면 포지션 창. 표는 데스크 폭만. -->
          <ul class="mlist" aria-label="보유 목록">
            {#each lines as l (l.key)}
              <li>
                <button type="button" class="mrow" class:wait={!l.held} onclick={(e) => openPosition(l, e)}>
                  <span class="ml">
                    <span class="mn">{l.name}</span>
                    <span class="ms tnum">{#if l.held}{l.qty.text}주 · 평단 {l.price.text}{:else}{l.status.text} · 지정가 {l.price.text}{/if}</span>
                  </span>
                  <span class="mr tnum">
                    {#if l.held}
                      <span class="mv">{l.evalAmt.text || l.mark.text || '—'}</span>
                      <span class="mp dir-{l.pnl.dir}">{l.pnl.text || '—'}{#if l.pnlPct.text} ({l.pnlPct.text}){/if}</span>
                    {:else}
                      <span class="mv dim">{l.entryGap?.text ? `진입까지 ${l.entryGap.text}` : '주문 대기'}</span>
                    {/if}
                  </span>
                </button>
              </li>
            {/each}
          </ul>
          <div class="tbl-wrap hold-wrap">
            <table class="tbl hold m-stack">
              <thead>
                <tr>
                  <th>종목</th>
                  <th>상태</th>
                  <th class="num">수량</th>
                  <th class="num" use:tip={'보유 = 평단, 체결 전 = 진입 지정가'}>평단 · 지정가</th>
                  <th class="num" use:tip={'러너 기준가 — 밑 글자는 그 값의 나이'}>현재가</th>
                  <th class="num" use:tip={'러너 표시 평가 — 진입 수수료와 가정 청산 수수료를 뺀 값'}>평가손익</th>
                  <th class="num" use:tip={'원가(평단 × 수량) 대비, 진입 · 가정 청산 수수료 뺌 — 체결 전 로트는 진입 지정가까지 거리'}>수익률</th>
                  <th class="num" use:tip={riskData?.rules.strength ?? null}>오늘</th>
                  <th class="num" use:tip={riskData?.rules.strength ?? null}>지수 대비</th>
                  <th class="num" use:tip={riskData?.rules.strength ?? null}>섹터 대비</th>
                  <th class="num" use:tip={riskData?.rules.beta ?? null}>베타</th>
                  <th class="num" use:tip={'걸린 손절 — 최초 손절 · 무효선 · 상향 사유는 툴팁'}>손절</th>
                  <th use:tip={'남은 사다리 다리 · 불타기 · 본진입(계획 · 걸림)과 익절선'}>다음 주문</th>
                  <th class="num" use:tip={riskData?.rules.sector ?? '평가 비중 — 평가액 ÷ 평가된 보유 합'}>비중</th>
                </tr>
              </thead>
              <tbody>
                {#each lines as l (l.key)}
                  <tr class:wait={!l.held}>
                    <td class="who">
                      <button type="button" class="link nm" onclick={(e) => openPosition(l, e)} use:tip={l.nameTip}>{l.name}</button>
                      <span class="sub">{#if l.code}<span class="mono">{l.code}</span>{/if}{#if l.code && l.meta} · {/if}{l.meta}</span>
                    </td>
                    <td class="st st-{l.status.tone}" data-l="상태" use:tip={l.status.tip}>{l.status.text}</td>
                    <td class="num tnum" class:empty={!l.qty.text} data-l="수량" use:tip={l.qty.tip}>{l.qty.text}</td>
                    <td class="num tnum" data-l={l.price.limit ? '지정가' : '평단'} use:tip={l.price.tip}>{l.price.text}{#if l.price.limit}<span class="sub lbl">지정가</span>{/if}</td>
                    <td class="num tnum" class:stale={l.mark.stale} class:empty={!l.mark.text} data-l="현재가" use:tip={l.mark.tip}>{l.mark.text}{#if l.mark.age}<span class="sub">{l.mark.age}</span>{/if}</td>
                    {#if l.held}
                      <td class="num tnum dir-{l.pnl.dir}" class:empty={!l.pnl.text} data-l="평가손익" use:tip={l.pnl.tip}>{l.pnl.text}</td>
                      <td class="num tnum dir-{l.pnlPct.dir}" class:empty={!l.pnlPct.text} data-l="수익률" use:tip={l.pnlPct.tip}>{l.pnlPct.text}</td>
                    {:else}
                      <td class="num tnum gap" colspan="2" class:empty={!l.entryGap?.text} data-l="진입까지" use:tip={l.entryGap?.tip ?? null}>{#if l.entryGap?.text}<span class="k lbl">진입까지</span> {l.entryGap.text}{/if}</td>
                    {/if}
                    <td class="num tnum dir-{l.today.dir}" class:empty={!l.today.text && !l.today.sub} data-l="오늘" use:tip={l.today.tip}>{l.today.text}{#if l.today.sub}<span class="sub">{l.today.sub}</span>{/if}</td>
                    <td class="num tnum dir-{l.vsIndex.dir}" class:empty={!l.vsIndex.text} data-l="지수 대비" use:tip={l.vsIndex.tip}>{l.vsIndex.text}</td>
                    <td class="num tnum dir-{l.vsSector.dir}" class:empty={!l.vsSector.text} data-l="섹터 대비" use:tip={l.vsSector.tip}>{l.vsSector.text}</td>
                    <td class="num tnum" class:empty={!l.beta.text} data-l="베타" use:tip={l.beta.tip}>{l.beta.text}</td>
                    <td class="num tnum" class:empty={!l.stop.text} data-l="손절" use:tip={l.stop.tip}>{l.stop.text}</td>
                    <td class="next" class:empty={l.next.lines.length === 0} data-l="다음 주문" use:tip={l.next.tip}>{#each l.next.lines as x, i (i)}<span class="ln tnum">{x}</span>{/each}</td>
                    <td class="num tnum" class:empty={!l.weight.text} data-l="비중" use:tip={l.weight.tip}>{l.weight.text}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {/if}
        <GapFold gaps={gapsIn(d.gaps, 'P4')} label={gapLabel} />
      </Section>
    </section>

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
      <div class="p3 mx">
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
      <div class="prisk mx"><PortfolioRisk {market} d={riskData} error={riskError} onretry={loadRisk} short={selShort} /></div>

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
      <div class="p5 mx">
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
  .seed {
    display: grid;
    gap: 10px;
    min-width: 0;
  }

  .seed.stale .big {
    opacity: 0.8;
  }

  .seed dl {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 32px;
    margin: 0;
  }

  .seed dl div {
    display: grid;
    gap: 2px;
    min-width: 0;
  }

  .seed dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .seed dd {
    margin: 0;
    font-size: var(--fs-16);
    color: var(--ink);
  }

  .seed dd.big {
    font-size: var(--fs-24);
    font-weight: 600;
  }

  .seed .parts {
    padding-top: 10px;
    border-top: 1px solid var(--line);
  }

  .seed dd .sub {
    display: block;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .seed .eq {
    margin: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  /* 폰 목록(토스식) — 데스크 폭에서는 표가 대신한다. */
  .mlist {
    display: none;
  }

  .src-line {
    margin: 0 0 8px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  @media (max-width: 760px) {
    .mx,
    .hold-wrap {
      display: none !important;
    }

    .mlist {
      display: grid;
      margin: 0;
      padding: 0;
      list-style: none;
    }

    .mrow {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 16px;
      width: 100%;
      min-height: 56px;
      padding: 8px 0;
      border: 0;
      background: none;
      color: inherit;
      font: inherit;
      text-align: left;
      cursor: pointer;
    }

    .mrow:active {
      background: var(--s2);
    }

    .ml,
    .mr {
      display: grid;
      gap: 2px;
      min-width: 0;
    }

    .mr {
      flex: none;
      justify-items: end;
      text-align: right;
    }

    .mn {
      overflow: hidden;
      font-size: var(--fs-15);
      color: var(--ink);
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .ms {
      font-size: var(--fs-12);
      color: var(--ink3);
    }

    .mv {
      font: 400 var(--fs-15) / 1.3 var(--f-mono);
      color: var(--ink);
    }

    .mv.dim {
      font-size: var(--fs-13);
      color: var(--ink3);
    }

    .mp {
      font: 400 var(--fs-13) / 1.3 var(--f-mono);
      color: var(--ink2);
    }

    .mp.dir-up {
      color: var(--up);
    }

    .mp.dir-down {
      color: var(--down);
    }

    .mrow.wait .mn {
      color: var(--ink2);
    }
  }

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

  .p2 {
    grid-column: span 8;
  }

  .p3 {
    grid-column: span 4;
  }

  .p6,
  .p5 {
    grid-column: span 6;
  }

  .prisk {
    grid-column: span 12;
  }

  @media (max-width: 1100px) {
    .grid > div {
      grid-column: 1 / -1;
    }
  }

  /* ── 보유 · 주문 한 표 — 화면 폭 전부, 표 글자 14, 숫자 오른쪽 · 고정폭. 칸 묶음은 선과 간격으로만. ── */
  .p4 {
    min-width: 0;
  }

  .hold {
    font-size: var(--fs-14);
  }

  .hold th {
    padding: 6px 16px 6px 0;
  }

  .hold td {
    padding: 9px 16px 9px 0;
    vertical-align: top;
  }

  .hold th:last-child,
  .hold td:last-child {
    padding-right: 0;
  }

  .hold .who {
    min-width: 10em;
  }

  .hold .nm {
    font-weight: 600;
  }

  .hold .sub {
    font-family: var(--f-mono);
    font-weight: 400;
  }

  .hold .who .sub {
    font-family: var(--f-sans);
  }

  .hold .st {
    white-space: nowrap;
    color: var(--ink2);
  }

  .hold .st-held {
    color: var(--ink);
  }

  .hold .st-check {
    color: var(--warn);
  }

  .hold .gap {
    color: var(--ink2);
  }

  .hold .gap .k {
    margin-right: 4px;
    font-family: var(--f-sans);
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .hold .next {
    font-size: var(--fs-13);
    color: var(--ink2);
    white-space: nowrap;
  }

  .hold .ln {
    display: block;
  }

  @media (max-width: 760px) {
    /* 폰 = 줄 쌓기(m-stack) — 빈 칸은 이름표만 남기지 않게 숨긴다(사유는 데스크 폭 툴팁). */
    .hold td.empty {
      display: none;
    }

    .hold .who {
      min-width: 0;
    }

    .hold .next {
      white-space: normal;
    }

    .hold .ln {
      display: inline;
    }

    .hold .ln + .ln::before {
      content: ' · ';
    }

    /* 칸 이름(data-l)이 이미 앞에 붙는다 — 칸 안의 같은 말은 숨긴다. */
    .hold .lbl {
      display: none;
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
