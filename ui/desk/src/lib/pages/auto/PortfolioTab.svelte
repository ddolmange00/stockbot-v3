<script lang="ts">
  /**
   * 자동매매 · 포트폴리오 › 모의투자 — plan/UI.md §5.2 P1–P6, 원천 §18 `ui.runtime_portfolio.v1`(요청 때 읽음) + §16
   * `ui.runtime_account.v1`(시장의 기본 계좌 = 배포가 선언한 모의 계좌, 정민님 2026-10-21 — Shadow 계좌 없음) + `ui.runtime_health.v1`
   * (전략 패키지). 장부 원문 · 브로커 쪽은 아래 PaperTab 이 같은 계좌로 그린다. 통화는 시장별로 — [합산]은 서버의 표시용 원화 환산(`combined`, 시장 띠의 USD/KRW,
   * 사이징에 쓰지 않음)을 그대로 보인다. 맨 위 계좌 판독은 증권사 그대로(FIX-1025 E5 — 계좌 주제의 `broker`: 총평가금액 · 예수금 ·
   * 주문가능현금 · 그날 수수료 · 매수 · 매도 금액, `broker_book` — execd 가 게시한 잔고 응답) — 화면은 더하거나 나누지 않고, 러너 장부는 계좌 진실로
   * 쓰지 않는다. 계좌 주제의 스냅샷이 바뀌면 다시 읽는다. 측정 전용이던 자산 곡선(P2) · 성과 귀속(P6) · 계약 공백 줄은
   * FIX-1025 E8 로 지웠다.
   * 보유 · 주문은 계좌마다 표 하나(정민님 10-22 — 셋으로 나뉘어 같은 종목을 되풀이하던 보유 · 보유 로트 · 보유별 강약을 합침): 로트 한 줄에
   * 러너 장부(`ui.runtime_portfolio.v1`) · 종목 강약(`ui.portfolio_risk.v1`) · 다음 주문과 진입까지 거리(`ui.scenario_board.v1?rows=LOT`)를
   * 잇는다(`holdings.ts`). 세 답은 같은 계기로 한 번씩 읽고, 포트 위험 패널은 같은 답의 포트 전체 칸만 그린다.
   */
  import { demandTopics, desk, exposeLive, requestRuntime } from '../../data/client.svelte';
  import type { FetchError } from '../../data/protocol';
  import type { RuntimeMarket, RuntimePortfolioData, RuntimePortfolioEnvelope } from '../../data/runtime';
  import type { AccountPnl } from '../../data/accountPnl';
  import type { PortfolioRiskEnvelope } from '../../data/portfolioRisk';
  import type { ScenarioBoardEnvelope } from '../../data/scenarioBoard';
  import { describeError } from '../../data/protocol';
  import { kstStamp, pct } from '../../format';
  import { NO_REASON, headClause, qualityText, reasonText } from '../../blank';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import Sheet from '../../shell/Sheet.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import FactList from '../../widgets/FactList.svelte';
  import PhoneBig from '../../widgets/PhoneBig.svelte';
  import PhoneHead from '../../widgets/PhoneHead.svelte';
  import PhoneMore from '../../widgets/PhoneMore.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import PhoneStats from '../../widgets/PhoneStats.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ToggleChip from '../../widgets/ToggleChip.svelte';
  import Absent from '../../widgets/state/Absent.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Term from '../../widgets/Term.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import { shareText } from './ledger';
  import Section from './Section.svelte';
  import PortfolioRisk from './PortfolioRisk.svelte';
  import RiskBudgetBar from './RiskBudgetBar.svelte';
  import { holdingFacts, holdingLines, holdingRow, holdingsHead, type HoldingLine } from './holdings';
  import { capCarried, capCells } from './capital';
  import { viewport } from '../../shell/viewport.svelte';
  import { leadOf } from './ledgerPhone';
  import { MARKET_WORD, absentShort, donutArcs as arcs, decimalText, moneyText, sourceLine } from './view';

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
  // ── 폰 시트(정민님 10-26 폰 문법): 보유 한 종목 · 아래 세 구획 · 계좌 판독. 닫히는 동안 내용이 남게 열쇠는 지우지 않는다. ──
  let holdKey = $state<string | null>(null);
  let holdOpen = $state(false);
  const holdSel = $derived(holdKey ? (lines.find((l) => l.key === holdKey) ?? null) : null);
  function openHold(key: string) {
    holdKey = key;
    holdOpen = true;
  }
  /** 보유 시트의 [포지션 창] — 시트를 닫고 포지션 창(시나리오 · 분할매수 · 익절 · 손절 · 차트)을 연다. */
  function positionFromSheet(l: HoldingLine) {
    holdOpen = false;
    overlays.open('modal', { type: 'holding', market, id: l.positionId, symbol: l.code, name: l.name, broker: l.broker, brokerWhy: l.brokerWhy }, { returnFocus: null });
  }
  type Block = 'alloc' | 'risk' | 'pkg';
  const BLOCK_TITLE: Record<Block, string> = { alloc: '배분 · 위험 예산', risk: '포트 위험', pkg: '배포된 전략 패키지' };
  let block = $state<Block | null>(null);
  let blockOpen = $state(false);
  function openBlock(b: Block) {
    block = b;
    blockOpen = true;
  }
  let seedOpen = $state(false);
  /** 폰 보유 — 첫 화면은 평가 비중 큰 앞 종목만, 나머지는 [더 보기](10-27 폰 시안 — 14종목이 한 화면 반을 채웠다). */
  const HOLD_FIRST = 5;
  let holdAll = $state(false);

  /** 증권사 잔고 기준인 보유 줄 수 — 표 머리 한 줄. */
  const brokerShown = $derived(lines.filter((l) => l.held && l.source === 'broker').length);
  const brokerHead = $derived.by(() => {
    const bh = d?.broker_holdings ?? null;
    const held = lines.filter((l) => l.held).length;
    if (held === 0) return null;
    // 평단 · 손익이 증권사 잔고 그대로면(정상) 머리 줄을 그리지 않는다 — 다른 출처(봇 장부)가 섞일 때만 한 마디(정민님 10-26 설명 문장 제거).
    if (bh === null) return { text: '평단 · 손익은 봇 장부 값', tip: '서버가 증권사 잔고 행을 싣지 않음 — 옛 서버' };
    if (bh.status !== 'READY') return { text: '평단 · 손익은 봇 장부 값', tip: `증권사 잔고 — ${bh.blank_reason ?? say('status', bh.status)}` };
    if (brokerShown === held) return null;
    return {
      text: `${held - brokerShown}종목은 봇 장부 값`,
      tip: `증권사 잔고 조회${bh.as_of ? ` · ${kstStamp(bh.as_of, now.minute)}` : ''} — 증권사 잔고에 없는 종목은 봇 장부 값(각 칸 툴팁)`,
    };
  });

  // 보이는 동안 30초마다 포트폴리오를 다시 읽는다(보유 · 주문 표 — 계좌 주제의 스냅샷은 서버가 바쁘면 늦는다).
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
  /** 폰 큰 숫자 · 숫자 칸의 금액(단위 없이 — 단위는 `unitOf` 가 작게). */
  function amtNum(v: string, currency: string | null): string {
    const n = Number(v);
    if (!Number.isFinite(n)) return decimalText(v);
    const krw = currency === 'KRW';
    const body = Math.abs(n).toLocaleString('ko-KR', { minimumFractionDigits: krw ? 0 : 2, maximumFractionDigits: krw ? 0 : 2 });
    return `${n < 0 ? '−' : ''}${body}`;
  }
  const unitOf = (currency: string | null) => (currency === 'KRW' ? '원' : (currency ?? ''));
  /**
   * 보유 평가손익 한 줄(정민님 10-27 "포폴에 수익 퍼센트" · 10-28 "평단대비 손실이나 수익 얼만지만 중요하지") — 서버 계좌 손익 묶음
   * `pnl.unrealized`(보유수량 × 기준가 − 증권사 매입금액, 수익률 = ÷ 매입금액) 그대로 — 보유 표의 평가손익 열과 같은 값의 합. 빈 값은
   * 사유 머리말.
   */
  function pnlLine(p: AccountPnl | null, why: string | null, currency: string): { text: string; tone: 'up' | 'down' | null; tip: string | null } {
    const u = p?.unrealized ?? null;
    if (u === null || u.amount === null) {
      const reason = u?.blank_reason ?? why;
      return { text: `평가손익 — ${headClause(reason ? reasonText(reason) : NO_REASON).head}`, tone: null, tip: reason ? reasonText(reason) : null };
    }
    const n = Number(u.amount);
    const sign = n > 0 ? '+' : '';
    const rate = u.pct !== null ? ` · ${Number(u.pct) > 0 ? '+' : ''}${decimalText(u.pct)}%` : '';
    return { text: `${u.label} ${sign}${amt(u.amount, currency)}${rate}`, tone: n > 0 ? 'up' : n < 0 ? 'down' : null, tip: u.yardstick };
  }
  /** 총평가금액 — 서버 계좌 손익 묶음의 값(`pnl.total_eval`)만. 묶음이 없으면 빈칸 + 그 사유. */
  function totalOf(p: AccountPnl | null, why: string | null): { value: string | null; why: string | null } {
    if (p) return { value: p.total_eval.amount, why: p.total_eval.blank_reason };
    return { value: null, why: why ?? NO_REASON };
  }
  /** 증권사가 적지 않은 금액 칸 — 글자는 '—', 툴팁은 그 칸의 사유(0 이 아니다). */
  function fig(v: string | null, currency: string, why: string | null | undefined): { text: string; tip: string | null } {
    if (v !== null) return { text: amt(v, currency), tip: null };
    return { text: '—', tip: why ? reasonText(why) : NO_REASON };
  }

</script>

{#snippet acts()}
  <div class="acts">
    <button type="button" class="act press" aria-haspopup="dialog" onclick={() => (seedOpen = true)}>계좌 상세</button>
    <button type="button" class="act press" aria-pressed={showCombined} onclick={() => (showCombined = !showCombined)}>두 시장 합산</button>
  </div>
{/snippet}

<div class="pf" data-market={market}>
  <!-- 요약(맨 위) — 장부 판독: [국장 KRW · 미장 USD · 합산] + 고른 장부의 수 한 줄 -->
  <section class="p1" aria-label="장부 판독">
    <!-- 넓은 화면 = 칩, 폰 = 큰 숫자 아래 같은 크기 단추 둘([계좌 상세] [두 시장 합산] — 정민님 10-27 "버튼들 ui개선", 시안 V2). -->
    {#if !viewport.narrow}<ToggleChip label="두 시장 합산" pressed={showCombined} ontoggle={() => (showCombined = !showCombined)} />{/if}
    {#if showCombined}
      {#if viewport.narrow}{@render acts()}{/if}
      {#if combined}
        <dl class="readout" class:stale={combined.status !== 'LIVE'}>
          <div><dt>합산 NAV</dt><dd class="tnum">{combined.total ? `${decimalText(combined.total)}원` : '—'}</dd></div>
          <div><dt>국장 NAV</dt><dd class="tnum">{combined.kr_nav ? `${decimalText(combined.kr_nav)}원` : '—'}</dd></div>
          <div><dt>미장 NAV</dt><dd class="tnum">{combined.us_nav ? `${decimalText(combined.us_nav)} USD` : '—'}</dd></div>
        </dl>
        <span class="aside" use:tip={[combined.note, combined.blank_reason].filter(Boolean).join(' · ') || null}>환율 {combined.fx?.rate ? decimalText(combined.fx.rate) : '—'}{combined.fx?.as_of ? ` · ${kstStamp(combined.fx.as_of, now.minute)} 기준` : ''}</span>
      {:else}
        <p class="why">합산 받는 중</p>
      {/if}
    {:else}
      <TopicBody state={accountTopic} topic={market === 'KR' ? 'runtimeAccountKr' : 'runtimeAccountUs'}>
        {#snippet skeleton()}<SkLines lines={1} />{/snippet}
        {#snippet children(acc)}
          {@const src = sourceLine(acc.data.runtime_source)}
          {@const bk = acc.data.broker_book}
          {#if bk && bk.cash}
            <!-- 계좌 = 증권사 그대로(FIX-1025 E5, 정민님 10-25) — 화면은 더하거나 나누지 않는다. 러너 장부는 계좌 진실로 쓰지 않는다. -->
            {@const c = bk.cash}
            {@const tv = totalOf(acc.data.pnl, acc.data.pnl_blank_reason)}
            {@const total = fig(tv.value, bk.currency, tv.why)}
            {@const dep = fig(c.deposit, bk.currency, c.why.deposit)}
            {@const ord = fig(c.orderable_cash, bk.currency, c.why.orderable_cash)}
            {@const fee = fig(bk.day.fees_today, bk.currency, bk.day.why.fees_today)}
            {@const buy = fig(bk.day.buy_amount_today, bk.currency, bk.day.why.buy_amount_today)}
            {@const sell = fig(bk.day.sell_amount_today, bk.currency, bk.day.why.sell_amount_today)}
            {@const asOf = c.total_eval_as_of ?? c.as_of}
            {#if viewport.narrow}
              <!-- 폰: 큰 숫자 = 언제나 총평가금액(정민님 10-27 "핵심인건데 왜 주문가능현금이 대단한거처럼 위에뜨지?") — 비면 '—' 와
                   그 자리의 사유, 아래 = 평가손익 · 수익률 한 줄, 주문가능현금은 작은 회색 줄. [계좌 자세히] = 시트(큰 숫자 + 숫자 칸 여섯,
                   미장처럼 서버가 증권사 값을 더한 총평가금액이면 그 기준 한 줄). -->
              {@const when = `${c.usable_now ? '증권사 잔고' : '지금 값 아님'}${asOf ? ` · ${kstStamp(asOf, now.minute)} 조회` : ''}`}
              {@const totalSub = tv.value !== null ? (c.total_eval_provisional_reason ? `정산 전 잠정 · ${when}` : when) : `값 없음 — ${headClause(total.tip ?? NO_REASON).head}`}
              {@const cell = (label: string, v: string | null, f: { tip: string | null }, hint: string | null = null) => ({ label, value: f.tip === null && v !== null ? amtNum(v, bk.currency) : null, unit: unitOf(bk.currency), why: f.tip ? headClause(f.tip).head : null, hint })}
              {@const pl = pnlLine(acc.data.pnl, acc.data.pnl_blank_reason, bk.currency)}
              <PhoneBig label="총평가금액" value={tv.value !== null ? amtNum(tv.value, bk.currency) : '—'} unit={tv.value !== null ? unitOf(bk.currency) : null} sub={totalSub}>
                <p class="ret tnum" class:up={pl.tone === 'up'} class:down={pl.tone === 'down'} use:tip={pl.tip}>{pl.text}</p>
                <p class="minor tnum" use:tip={ord.tip}>주문가능 {ord.text}</p>
                {@render acts()}
              </PhoneBig>
              <!-- 자금(10-28) — 총평가금액은 위 큰 숫자, 아래 칸 = 보유 평가 · 투입 · 추매 예약 · 걸린 매수 · 신규 진입 가능(· 추매 부족). 서버 `capital` 그대로. -->
              {#if acc.data.capital}
                <PhoneStats label="자금" stats={capCells(acc.data.capital, true, acc.data.pnl, acc.data.pnl_blank_reason).map((x) => ({ label: x.label, value: x.value, unit: x.extra ? `${x.unit} · ${x.extra}` : x.unit, why: x.why }))} />
                {#if capCarried(acc.data.capital)}<p class="minor">{capCarried(acc.data.capital)}</p>{/if}
              {:else}
                <p class="minor">자금 — {headClause(reasonText(acc.data.capital_blank_reason)).head}</p>
              {/if}
              <Sheet open={seedOpen} onclose={() => (seedOpen = false)} label="증권사 계좌">
                {#snippet head()}<div class="sh-head"><span class="sh-t">증권사 계좌</span><span class="sh-a">{MARKET_WORD[market]}</span></div>{/snippet}
                <div class="psheet">
                  <PhoneBig label="총평가금액" value={tv.value !== null ? amtNum(tv.value, bk.currency) : '—'} unit={tv.value !== null ? unitOf(bk.currency) : null} sub={totalSub}>
                    <p class="ret tnum" class:up={pl.tone === 'up'} class:down={pl.tone === 'down'} use:tip={pl.tip}>{pl.text}</p>
                  </PhoneBig>
                  {#if c.total_eval_basis}<p class="sh-note">총평가금액 = {c.total_eval_basis.split(' — ')[0]}</p>{/if}
                  {#if c.total_eval_provisional_reason}<p class="sh-note">{c.total_eval_provisional_reason}</p>{/if}
                  <PhoneStats
                    label="증권사 계좌"
                    stats={[
                      cell('주문가능현금', c.orderable_cash, ord, '증권사가 지금 주문에 쓸 수 있다고 답한 현금'),
                      cell('예수금', c.deposit, dep, '증권사 예수금 — 매수 대금은 결제(국장 D+2) 전까지 아직 빠지지 않음'),
                      { label: '보유', value: bk.holdings === null ? null : String(bk.holdings.length), unit: '종목', why: bk.holdings === null ? headClause(reasonText(bk.holdings_blank_reason)).head : null },
                      cell('오늘 매수', bk.day.buy_amount_today, buy),
                      cell('오늘 매도', bk.day.sell_amount_today, sell),
                      cell('오늘 수수료', bk.day.fees_today, fee, '증권사 잔고의 그날 수수료 · 세금'),
                    ]}
                  />
                  {#if !c.usable_now}<p class="sh-note" use:tip={c.blank_reason ? reasonText(c.blank_reason) : null}>지금 값이 아님 — {headClause(c.blank_reason ? reasonText(c.blank_reason) : qualityText(c.quality)).head}</p>{/if}
                  {#if src.tone !== 'ok'}<p class="sh-note" use:tip={[src.text, src.tip].join(' · ')}>러너 원천 — {headClause(src.text).head}</p>{/if}
                </div>
              </Sheet>
            {:else}
            {@const plDesk = pnlLine(acc.data.pnl, acc.data.pnl_blank_reason, bk.currency)}
            <div class="seed" class:stale={!c.usable_now}>
              <dl class="hl">
                <div><dt use:tip={'증권사 잔고의 총평가금액 — 증권사가 계산한 계좌 전체(예수금 + 보유 평가)'}>총평가금액</dt><dd class="tnum big" use:tip={total.tip ?? c.total_eval_provisional_reason ?? c.total_eval_basis}>{total.text}</dd></div>
                <div><dt use:tip={'증권사 예수금 — 매수 대금은 결제(국장 D+2) 전까지 아직 빠지지 않음'}>예수금</dt><dd class="tnum" use:tip={dep.tip}>{dep.text}</dd></div>
                <div><dt use:tip={'증권사가 지금 주문에 쓸 수 있다고 답한 현금'}>주문가능현금</dt><dd class="tnum" use:tip={ord.tip}>{ord.text}</dd></div>
                <div><dt>평가손익 · 수익률</dt><dd class="tnum" class:up={plDesk.tone === 'up'} class:down={plDesk.tone === 'down'} use:tip={plDesk.tip}>{plDesk.text.replace(/^평가손익 /, '')}</dd></div>
              </dl>
              <dl class="parts">
                <div><dt>보유 종목</dt><dd class="tnum" use:tip={bk.holdings === null ? reasonText(bk.holdings_blank_reason) : null}>{bk.holdings === null ? '—' : `${bk.holdings.length}종목`}</dd></div>
                <div><dt use:tip={'증권사 잔고의 그날 수수료 · 세금'}>오늘 수수료</dt><dd class="tnum" use:tip={fee.tip}>{fee.text}</dd></div>
                <div><dt>오늘 매수 금액</dt><dd class="tnum" use:tip={buy.tip}>{buy.text}</dd></div>
                <div><dt>오늘 매도 금액</dt><dd class="tnum" use:tip={sell.tip}>{sell.text}</dd></div>
              </dl>
              <!-- 자금(10-28) — 서버 `capital` 의 칸 그대로(더하거나 나누지 않음), 총평가금액은 위 큰 숫자, 값이 없으면 사유 머리말. -->
              {#if acc.data.capital}
                <dl class="parts cap" aria-label="자금">
                  {#each capCells(acc.data.capital, false, acc.data.pnl, acc.data.pnl_blank_reason) as x (x.label)}
                    <div><dt>{x.label}</dt>{#if x.value !== null}<dd class="tnum">{x.value}{x.unit === '원' ? x.unit : ` ${x.unit}`}{#if x.extra}<span class="cx">{` · ${x.extra}`}</span>{/if}</dd>{:else}<dd class="why">{x.why}</dd>{/if}</div>
                  {/each}
                </dl>
                {#if capCarried(acc.data.capital)}<p class="eq">{capCarried(acc.data.capital)}</p>{/if}
              {:else}
                <p class="eq">자금 — {headClause(reasonText(acc.data.capital_blank_reason)).head}</p>
              {/if}
              <p class="eq tnum">증권사 잔고{c.total_eval_as_of ?? c.as_of ? ` ${kstStamp((c.total_eval_as_of ?? c.as_of)!, now.minute)} 조회` : ''}{#if c.total_eval_provisional_reason} · <span use:tip={c.total_eval_provisional_reason}>총평가 정산 전 잠정</span>{/if}{#if !c.usable_now} · <span use:tip={c.blank_reason ? reasonText(c.blank_reason) : null}>지금 값이 아님 — {c.blank_reason ? reasonText(c.blank_reason) : qualityText(c.quality)}</span>{/if}</p>
            </div>
            {#if src.tone !== 'ok'}<span class="aside" use:tip={src.tip}>{src.text}</span>{/if}
            {/if}
          {:else}
            <!-- 폰: 서버 사유 원문(배포 · 상태 파일 이름이 섞인 문장)은 화면에 펼치지 않고 빈 원을 누르면(Mark) — 데스크는 그대로. -->
            <Absent what="증권사 계좌" reason={[bk ? bk.cash_blank_reason : acc.data.broker_book_blank_reason, `원천 ${src.text}`].filter(Boolean).join(' · ')} short={absentShort(acc.data.runtime_source) ?? (viewport.narrow ? '증권사 계좌 값 없음' : null)} />
          {/if}
        {/snippet}
      </TopicBody>
    {/if}
  </section>

  {#if error && d === null}
    <ErrorState {error} pending={loading} onretry={load} />
  {:else if d === null}
    <SkLines lines={10} />
  {:else}
    {#if d.blank_reason && viewport.narrow}
      <!-- 폰: 서버 사유는 머리말만, 문장 전체는 툴팁. -->
      {@const h = headClause(d.blank_reason)}
      <p class="note warn" use:tip={h.tip}>{MARKET_WORD[market]} 포트폴리오 — {h.head}</p>
    {:else if d.blank_reason}<p class="note warn">{MARKET_WORD[market]} 포트폴리오 — {d.blank_reason}</p>{/if}
    {#if error}<ErrorState {error} pending={loading} onretry={load} compact />{/if}
    <!-- 보유 · 주문 — 계좌마다 표 하나(로트 한 줄, holdings.ts). 체결 전 로트는 손익 칸 대신 진입까지 거리. -->
    <section class="p4" aria-label="보유 · 주문">
      <Section dense id="pf-p4" title="보유 · 주문" meta={{ tone: 'muted', text: `${MARKET_WORD[market]}${d.holdings ? ` · ${holdingsHead(lines)}` : ''}` }}>
        {#if d.holdings === null}
          <Absent what="보유" reason={d.account_blank_reason} short={selShort ?? (viewport.narrow ? '보유 값 없음' : null)} />
        {:else if lines.length === 0}
          <p class="blank">보유 · 걸린 진입 주문 없음</p>
        {:else}
          {#if brokerHead}<p class="src-line" use:tip={brokerHead.tip}>{brokerHead.text}</p>{/if}
          {#if viewport.narrow}
          <!-- 폰 = 한 종목 한 행(정민님 10-26 · 10-28 토스 내 주식): 이름 | 평가금액 · 그 아래 평가손익(수익률), 회색 줄 = 수량 · 평단. 누르면 보유 시트(표의 칸 전부 + 포지션 창). -->
          <ul class="mlist" aria-label="보유 목록">
            {#each holdAll ? lines : lines.slice(0, HOLD_FIRST) as l (l.key)}
              {@const r = holdingRow(l)}
              <li><PhoneRow title={r.title} lead={leadOf(l.name, l.code)} line={r.line} value={r.value} valueTone={r.valueTone} note={r.note} noteTone={r.noteTone} label="{l.name} 보유 자세히" onopen={() => openHold(l.key)} /></li>
            {/each}
          </ul>
          {#if lines.length > HOLD_FIRST}
            <PhoneMore text={holdAll ? '앞 종목만 보기' : `${lines.length - HOLD_FIRST}종목 더 보기`} onclick={() => (holdAll = !holdAll)} />
          {/if}
          {:else}
          <div class="tbl-wrap hold-wrap">
            <table class="tbl hold m-stack">
              <thead>
                <tr>
                  <th>종목</th>
                  <th>상태</th>
                  <th class="num">수량</th>
                  <th class="num" use:tip={'보유 = 평단, 체결 전 = 진입 지정가'}>평단 · 지정가</th>
                  <th class="num" use:tip={'러너 기준가 — 밑 글자는 그 값의 나이'}>현재가</th>
                  <th class="num">평가금액</th>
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
                    <!-- 평가금액(10-28) — 이 로트의 서버 평가금액 그대로(증권사 행이 있으면 그 값). 보유인데 값이 없으면 사유 머리말. -->
                    <td class="num tnum" class:empty={!l.held} data-l="평가금액">{#if l.evalAmt.text}{l.evalAmt.text}{:else if l.held}<span class="sub">{headClause(l.evalAmt.tip ?? NO_REASON).head}</span>{/if}</td>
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
        {/if}
      </Section>
    </section>

    {#snippet allocBody(dd: RuntimePortfolioData)}
          {#if dd.allocation}
            {@const al = dd.allocation}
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
            <Absent what="배분" reason={dd.account_blank_reason} short={selShort ?? (viewport.narrow ? '배분 값 없음' : null)} />
          {/if}
          <div class="rb"><RiskBudgetBar budget={dd.risk_budget} compact blank={dd.account_blank_reason ?? dd.blank_reason} /></div>
    {/snippet}

    {#snippet pkgBody()}
          {#if packages}
            {#if packages.members.length === 0}
              <p class="blank">배포된 전략 패키지 없음{packages.blank_reason ? ` — ${packages.blank_reason}` : ''}</p>
            {:else}
              <div class="tbl-wrap">
                <table class="tbl">
                  <thead><tr><th>전략 패키지</th><th>버전</th><th>상태</th></tr></thead>
                  <tbody>
                    {#each packages.members as m (m.state_dir + m.package_id)}
                      <tr><td><Term domain="strategy" code={m.strategy_id} />{#if m.held}<span class="dim"> · 이전 버전 — 이 버전으로 산 보유분만 관리</span>{/if}</td><td class="mono dim">{m.version ?? `— ${reasonText(packages.blank_reason)}`}</td><td><Term domain="deploymentState" code={m.runtime_state} /></td></tr>
                    {/each}
                  </tbody>
                </table>
              </div>
            {/if}
          {:else}
            <p class="blank">전략 패키지 — 러너 시스템 주제를 받는 중</p>
          {/if}
    {/snippet}

    {#if viewport.narrow}
      <!-- 폰(10-27 폰 시안): 배분 · 위험 예산 / 포트 위험 / 전략 패키지 = 숫자 칸 한 줄(서버 값 하나씩), 칸을 누르면 그 구획 전부가 시트에.
           칸 아래 한 줄 = 포트 베타 · 기준 지수 · 섹터 수(서버 값). -->
      {@const rb = d.risk_budget}
      {@const rs = riskData?.summary ?? null}
      <div class="ph-blocks">
        <PhoneHead title="위험 · 배분" />
        <PhoneStats
          label="위험 · 배분"
          stats={[
            { label: '위험 예산 사용', value: rb?.used_bp != null ? `${(rb.used_bp / 100).toFixed(2)}` : null, unit: '%', why: d.allocation ? '예산 값 없음' : '배분 값 없음', onopen: () => openBlock('alloc') },
            { label: '전략 패키지', value: packages ? String(packages.members.length) : null, unit: '개', why: '받는 중', onopen: () => openBlock('pkg') },
          ]}
        />
        {#if riskData}
          <p class="ph-sub">{[rs?.portfolio_beta != null ? `포트 베타 ${rs.portfolio_beta.toFixed(2)}` : null, riskData.strength.benchmark_today_pct != null ? `기준 지수 ${pct(riskData.strength.benchmark_today_pct)}` : null, `섹터 ${riskData.sectors.length}`].filter(Boolean).join(' · ')}</p>
        {/if}
      </div>
      <Sheet open={blockOpen && block !== null} onclose={() => (blockOpen = false)} label={block ? BLOCK_TITLE[block] : '구획'}>
        {#snippet head()}<div class="sh-head"><span class="sh-t">{block ? BLOCK_TITLE[block] : ''}</span></div>{/snippet}
        <div class="psheet">
          {#if block === 'alloc'}
            {@render allocBody(d)}
          {:else if block === 'risk'}
            <PortfolioRisk {market} d={riskData} error={riskError} onretry={loadRisk} short={selShort} />
          {:else if block === 'pkg'}
            {@render pkgBody()}
          {/if}
        </div>
      </Sheet>
      <Sheet open={holdOpen && holdSel !== null} onclose={() => (holdOpen = false)} label="{holdSel?.name ?? '보유'} 자세히">
        {#snippet head()}
          {#if holdSel}
            {@const r = holdingRow(holdSel)}
            <div class="sh-head">
              <span class="sh-t">{holdSel.name}</span>
              {#if holdSel.code}<span class="sh-a tnum">{holdSel.code}</span>{/if}
              {#if r.value}<span class="sh-v tnum" class:up={r.valueTone === 'up'} class:down={r.valueTone === 'down'}>{r.value}</span>{/if}
            </div>
          {/if}
        {/snippet}
        {#if holdSel}
          {@const l = holdSel}
          <div class="psheet">
            <FactList facts={holdingFacts(l)} label="{l.name} 보유" />
            <button type="button" class="ps-btn" onclick={() => positionFromSheet(l)}>포지션 창 — 걸린 주문 · 분할매수 · 익절 · 손절 · 차트 →</button>
          </div>
        {/if}
      </Sheet>
    {:else}
    <div class="grid">
      <!-- P3 배분 · 위험 예산 -->
      <div class="p3 mx">
        <Section dense id="pf-p3" title="배분 · 위험 예산" meta={d.allocation ? { tone: d.allocation.sleeves_match_deployed ? 'muted' : 'warn', text: d.allocation.sleeves_match_deployed ? '원가 기준' : '슬리브 원가 ≠ 투입 원가' } : null}>
          {@render allocBody(d)}
        </Section>
      </div>

      <!-- 포트 위험(DESK-1018 C3) — 섹터 노출 · 베타 · 상관 · 오늘 손익, 서버 계산 그대로 -->
      <div class="prisk mx"><PortfolioRisk {market} d={riskData} error={riskError} onretry={loadRisk} short={selShort} /></div>

      <!-- P5 배포된 전략 패키지 -->
      <div class="p5 mx">
        <Section dense id="pf-p5" title="배포된 전략 패키지" meta={packages ? { tone: 'muted', text: `배포 개정 ${packages.active_revision ?? '—'}` } : null}>
          {@render pkgBody()}
        </Section>
      </div>
    </div>
    {/if}

    {#if env}<p class="foot">{kstStamp(env.generated_at, now.minute)} 갱신</p>{/if}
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

  .seed dd.up {
    color: var(--up);
  }

  .seed dd.down {
    color: var(--down);
  }

  .seed .parts {
    padding-top: 10px;
    border-top: 1px solid var(--line);
  }

  /* 자금 줄의 빈 칸 = 사유 머리말(작은 회색 — 숫자 0 이 아니다), 걸린 매수 건수 = 금액 옆 작은 글자. */
  .seed dd.why {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .seed .cx {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .seed .eq {
    margin: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .src-line {
    margin: 0 0 8px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  /* 폰(10-27 폰 시안, 정민님 "저런느낌좋아") — 계좌 = 큰 숫자 하나 + 알약(시트), 보유 = 앞 원 + 한 종목 한 행(앞 다섯 + 더 보기),
     세 구획 = 숫자 칸 한 줄(칸을 누르면 시트). 표 · 격자는 폰에서 그리지 않는다(마크업 분기). */
  @media (max-width: 760px) {
    .mlist,
    .ph-blocks {
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      min-width: 0;
      margin: 0;
      padding: 0;
      list-style: none;
    }

    /* 계좌 판독 — 큰 숫자가 폭 전부(아래 기본 .p1 규칙보다 뒤에 서도 이기게 .pf 를 붙인다). 폰은 칩 대신 큰 숫자 아래 단추 줄. */
    .pf .p1 {
      flex-direction: column;
      align-items: stretch;
      gap: 4px;
    }

    /* 큰 숫자 아래 단추 두 개 — 같은 폭 · 44px(토스 [총 자산 보기] 한 줄 ← 시안 V2). 누른 [두 시장 합산]은 잉크 바탕. */
    .acts {
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: 8px;
      margin-top: 4px;
    }

    .act {
      min-height: 44px;
      border: 0;
      border-radius: var(--r-ctl, 8px);
      background: var(--s2);
      color: var(--ink);
      font: inherit;
      font-size: 15px;
      font-weight: 600;
      cursor: pointer;
    }

    .act[aria-pressed='true'] {
      background: var(--ink);
      color: var(--bg);
    }

    /* 주문가능현금 — 큰 숫자 아래 작은 회색 줄(핵심 숫자는 총평가금액 하나). */
    .minor {
      margin: 0 0 10px;
      font-size: 13px;
      color: var(--ink3);
    }

    /* 보유 평가손익 한 줄 — 큰 숫자 바로 아래, 손익 색(상승 빨강 · 하락 파랑). */
    .ret {
      margin: -4px 0 4px;
      font-size: 15px;
      font-weight: 600;
      color: var(--ink2);
    }

    .ret.up {
      color: var(--up);
    }

    .ret.down {
      color: var(--down);
    }

    .ph-sub,
    .sh-note {
      margin: 6px 0 0;
      font-size: 12px;
      color: var(--ink3);
    }

    .sh-head {
      display: flex;
      align-items: baseline;
      gap: 8px;
      width: 100%;
      min-width: 0;
    }

    .sh-t {
      min-width: 0;
      font-size: 19px;
      font-weight: 600;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .sh-a {
      flex: none;
      font-size: 13px;
      color: var(--ink3);
    }

    .sh-v {
      margin-left: auto;
      font-size: 19px;
      font-weight: 600;
      white-space: nowrap;
    }

    .sh-v.up {
      color: var(--up);
    }

    .sh-v.down {
      color: var(--down);
    }

    .psheet {
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 4px;
      padding: 0 16px 20px;
    }

    .ps-btn {
      display: flex;
      align-items: center;
      min-height: 48px;
      padding: 0;
      font-size: var(--fs-15);
      color: var(--ink);
      text-align: left;
      background: none;
      border: 0;
      border-top: 1px solid var(--line);
      cursor: pointer;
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

  .readout dt {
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
    grid-auto-flow: row dense;
    gap: 18px 28px;
  }

  .p3,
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

  /* 1280 대 데스크 — 평가금액 칸이 더해진 15칸이 표 폭 안에 들게 칸 사이만 좁힌다(글자 크기는 그대로). 표 칸 여백은 아래 `.tbl td`
     (10px)가 정하므로 그보다 강한 `.tbl.hold` 로. */
  @media (max-width: 1360px) {
    .tbl.hold th:not(:last-child),
    .tbl.hold td:not(:last-child) {
      padding-right: 7px;
    }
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
