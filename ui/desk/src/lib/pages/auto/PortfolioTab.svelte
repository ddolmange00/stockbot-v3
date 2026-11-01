<script lang="ts">
  /**
   * 자동매매 › 포트폴리오 › 모의투자 — DESK-1101 §5-5 시안 B(정민님 11-01 "abbabb": 목록 + 선택 종목 상세). 원천 §18 `ui.runtime_portfolio.v1`
   * (요청 때 읽음) · `ui.portfolio_risk.v1` · `ui.scenario_board.v1?rows=LOT` — 셋을 같은 계기로 한 번씩 읽고 나눠 쓴다:
   * - 맨 위 띠 = 포트폴리오 답 한 번 읽은 값만(`portfolioBand.ts`): 총평가 · 현금(증권사 주문가능현금 하나) · 평가손익 · 오늘 실현(수익 화면과 같은
   *   서버 계산) · 위험 예산(손절 시 위험 · 표시용 경고선) · 배분 도넛(원가 share_bp). 예수금 · 그날 매수/매도/수수료 · 자금 칸은 [계좌 상세].
   * - PC = 보유 목록(종목 · 수량 · 평단 · 현재가 · 평가금액 · 평가손익 · 수익률 · 비중, 이름 밑 전략 이름표) | 고른 종목 상세(HoldingDetail —
   *   가격 축 하나 · 위험 · 보유 기록). 폰 = 한 종목 한 행 → 아래 시트(같은 상세).
   * - 그 아래 = 섹터 · 보유 · 포트 위험 · 위험 예산과 슬리브 원가. 모의투자 대회 · 확인 필요 주문 · 대사는 PortfolioHost 가 이 아래에.
   * 옮긴 것(§5-10): 두 시장 합산 · 주문 · 체결 기록 → 수익, 배포된 전략 패키지 → 전략, 보유끼리 상관 → 지움(정민님).
   * 화면은 계좌 진실을 만들지 않는다 — 증권사 값은 서버가 실은 그대로, 러너 장부는 계좌 진실로 쓰지 않는다(FIX-1025 E5).
   */
  import { demandTopics, desk, exposeLive, requestRuntime } from '../../data/client.svelte';
  import type { FetchError } from '../../data/protocol';
  import type { RuntimeMarket, RuntimePortfolioEnvelope } from '../../data/runtime';
  import type { PortfolioRiskEnvelope } from '../../data/portfolioRisk';
  import type { ScenarioBoardEnvelope } from '../../data/scenarioBoard';
  import { describeError } from '../../data/protocol';
  import { kstStamp } from '../../format';
  import { headClause, qualityText, reasonText } from '../../blank';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import AnchorPopover from '../../shell/AnchorPopover.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import Sheet from '../../shell/Sheet.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import PhoneBig from '../../widgets/PhoneBig.svelte';
  import PhoneHead from '../../widgets/PhoneHead.svelte';
  import PhoneMore from '../../widgets/PhoneMore.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import PhoneStats from '../../widgets/PhoneStats.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Absent from '../../widgets/state/Absent.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Term from '../../widgets/Term.svelte';
  import AccountDetail from './AccountDetail.svelte';
  import HoldingDetail from './HoldingDetail.svelte';
  import { holdingLines, holdingRow, holdingsHead, type HoldingLine } from './holdings';
  import { shareText } from './ledger';
  import { leadOf } from './ledgerPhone';
  import { allocParts, bandCells, riskBar } from './portfolioBand';
  import PortfolioRisk from './PortfolioRisk.svelte';
  import RiskBudgetBar from './RiskBudgetBar.svelte';
  import Section from './Section.svelte';
  import SectorSeats from './SectorSeats.svelte';
  import { MARKET_WORD, absentShort, decimalText, donutArcs } from './view';

  $effect(() => demandTopics('auto-portfolio', ['runtimeAccountKr', 'runtimeAccountUs']));

  /** 시장 = 자동매매 맨 위 한 곳의 선택(정보구조 v2). */
  let { market }: { market: RuntimeMarket } = $props();
  /** 보이는 동안 포트폴리오를 다시 읽는 주기. */
  const PORTFOLIO_REFRESH_MS = 30_000;
  let env = $state.raw<RuntimePortfolioEnvelope | null>(null);
  let error = $state<FetchError | null>(null);
  let loading = $state(false);
  let seq = 0;

  const accountTopic = $derived(market === 'KR' ? desk.runtimeAccountKr : desk.runtimeAccountUs);
  /** 다시 읽는 계기 = 시장 선택 · 그 시장 기본(모의) 계좌 주제의 새 스냅샷(체결 · 예약이 바뀌면 바뀐다). */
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

  // 포트 위험(종목 강약 · 섹터 · 베타)과 시나리오 보드의 로트(다음 주문 · 가격 축 · 진입까지 거리) — 같은 계기로 한 번씩.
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
  /** 보유 목록의 줄(로트 한 줄 — 보유 먼저 평가 비중 큰 순, 체결 전 로트 뒤). */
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
  // ⑩ 보이는 종목을 수집기가 오늘 1분봉으로 받게 알린다(정민님 결정 2026-10-13 — 수요 알림만, 판정 · 주문과 무관). 보유 목록.
  $effect(() => {
    if (!d?.holdings) return;
    return exposeLive('LIST', d.holdings.flatMap((h) => (h.symbol ? [{ market, symbol: h.symbol }] : [])));
  });
  // 고른 시장의 러너 원천이 준비되지 않았으면 구획은 짧은 말만 — 사유 전문은 툴팁(2026-10-11 D1).
  const selShort = $derived.by(() => {
    const src = accountTopic.env?.data.runtime_source ?? null;
    return src ? absentShort(src) : null;
  });

  // ── 고른 종목: PC = 오른쪽 패널이 늘 한 종목(고른 줄이 없으면 맨 위 줄), 폰 = 누른 줄의 시트. 닫히는 동안 내용이 남게 열쇠는 지우지 않는다. ──
  let selected = $state<string | null>(null);
  let sheetOpen = $state(false);
  const current = $derived.by<HoldingLine | null>(() => {
    const hit = selected ? lines.find((l) => l.key === selected) : undefined;
    if (hit) return hit;
    return viewport.narrow ? null : (lines[0] ?? null);
  });
  function pick(l: HoldingLine) {
    selected = l.key;
    if (viewport.narrow) sheetOpen = true;
  }
  /** 고른 로트의 위험 예산 몫 — 없으면 그 까닭. */
  const riskPos = $derived(current && d?.risk_budget ? (d.risk_budget.by_position.find((p) => p.position_id === current.positionId) ?? null) : null);
  const riskPosWhy = $derived(d?.risk_budget ? '위험 예산에 이 로트 없음' : (d?.account_blank_reason ?? d?.blank_reason ?? '위험 예산 없음'));
  /** [포지션 창] — 차트 · 걸린 주문 · 분할매수 · 익절 · 손절 줄(정민님 10-22). 폰은 시트를 닫고 연다. */
  function openPosition(l: HoldingLine, event: Event) {
    const from = viewport.narrow ? null : (event.currentTarget as HTMLElement);
    sheetOpen = false;
    overlays.open('modal', { type: 'holding', market, id: l.positionId, symbol: l.code, name: l.name, broker: l.broker, brokerWhy: l.brokerWhy }, { returnFocus: from });
  }

  // ── 계좌 상세(PC 앵커 팝오버 · 폰 시트) ──
  let acctBtn = $state<HTMLElement | null>(null);
  let acctOpen = $state(false);
  /** 폰 보유 — 첫 화면은 평가 비중 큰 앞 종목만, 나머지는 [더 보기](10-27 폰 시안). */
  const HOLD_FIRST = 5;
  let holdAll = $state(false);
  /** 폰 아래 구획 시트(섹터 · 보유 / 포트 위험 · 위험 예산). */
  type Block = 'sector' | 'risk';
  let block = $state<Block | null>(null);
  let blockOpen = $state(false);

  const cells = $derived(d ? bandCells(d, now.ms) : []);
  /**
   * 증권사 잔고가 있으나 지금 값이 아님(장 마감 뒤 현금 조회 만료 등 — 서버 `broker_book.cash.usable_now = false`, 금액은 남아 있다): 띠의
   * 총평가 · 현금을 흐리게 하고 그 까닭을 띠 아래 한 줄로(낡은 값을 정상처럼 보이지 않는다, AGENTS §3).
   */
  const brokerCash = $derived(accountTopic.env?.data.broker_book?.cash ?? null);
  const staleNote = $derived(brokerCash && !brokerCash.usable_now ? headClause(brokerCash.blank_reason ? reasonText(brokerCash.blank_reason) : qualityText(brokerCash.quality)) : null);
  const cellOf = (k: string) => cells.find((c) => c.key === k) ?? null;
  const bar = $derived(d ? riskBar(d.risk_budget) : null);
  const parts = $derived(d ? allocParts(d.allocation) : []);
  const arcs = $derived(donutArcs(parts));
  const ALLOC_TONE: Record<string, string> = { CASH: 'var(--ink3)', RESERVED: 'var(--pt)', DEPLOYED: 'var(--ink)', OPEN_FEE_BASIS: 'var(--ink2)' };

  /** 증권사 잔고 기준이 아닌 보유 줄 수 — 목록 머리 한 마디(정상이면 그리지 않는다, 정민님 10-26 설명 문장 제거). */
  const brokerHead = $derived.by(() => {
    const bh = d?.broker_holdings ?? null;
    const held = lines.filter((l) => l.held).length;
    if (held === 0) return null;
    if (bh === null) return { text: '평단 · 손익은 봇 장부 값', tip: '서버가 증권사 잔고 행을 싣지 않음 — 옛 서버' };
    if (bh.status !== 'READY') return { text: '평단 · 손익은 봇 장부 값', tip: `증권사 잔고 — ${bh.blank_reason ?? say('status', bh.status)}` };
    const shown = lines.filter((l) => l.held && l.source === 'broker').length;
    if (shown === held) return null;
    return { text: `${held - shown}종목은 봇 장부 값`, tip: `증권사 잔고 조회${bh.as_of ? ` · ${kstStamp(bh.as_of, now.minute)}` : ''} — 증권사 잔고에 없는 종목은 봇 장부 값(각 칸 툴팁)` };
  });

  // 보이는 동안 30초마다 포트폴리오를 다시 읽는다(계좌 주제의 스냅샷은 서버가 바쁘면 늦는다).
  $effect(() => {
    void market;
    const timer = setInterval(() => {
      if (document.visibilityState === 'visible' && !loading) load();
    }, PORTFOLIO_REFRESH_MS);
    return () => clearInterval(timer);
  });
</script>

{#snippet allocDonut(size: number)}
  <svg class="donut" style:width="{size}px" style:height="{size}px" viewBox="0 0 100 100" role="img" aria-label="원가 기준 배분 {parts.map((p) => `${p.label} ${p.text}`).join(' · ')}">
    <circle cx="50" cy="50" r="42" class="track" />
    {#each arcs as a (a.key)}<path d={a.d} class="arc" style:stroke={ALLOC_TONE[a.key] ?? 'var(--ink2)'} />{/each}
  </svg>
{/snippet}

{#snippet sleeves()}
  {#if d?.allocation}
    {@const al = d.allocation}
    <div class="tbl-wrap">
      <table class="tbl sleeves">
        <thead><tr><th>슬리브</th><th class="num">건</th><th class="num">비중</th><th class="num">원가</th></tr></thead>
        <tbody>
          {#each al.by_sleeve as s (s.sleeve)}
            <tr>
              <td><Term domain="sleeve" code={s.sleeve} /></td>
              <td class="num tnum">{s.positions}</td>
              <td class="num tnum">{shareText(s.share_bp)}</td>
              <td class="num tnum">{decimalText(s.cost_basis)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    {#if !al.sleeves_match_deployed}<p class="note warn">슬리브 원가 합 ≠ 투입 원가</p>{/if}
  {/if}
{/snippet}

<div class="pf" data-market={market}>
  {#if error && d === null}
    <ErrorState {error} pending={loading} onretry={load} />
  {:else if d === null}
    <SkLines lines={10} />
  {:else}
    {@const total = cellOf('total')}
    {#if viewport.narrow}
      <!-- 폰(10-27 폰 문법): 큰 숫자 = 총평가, 아래 = 평가손익 한 줄 · 현금 · 위험 예산 · 오늘 실현 칸, [계좌 상세] 시트. -->
      {@const u = cellOf('unrealized')}
      <section class="ph-top" aria-label="계좌 요약">
        <PhoneBig label={total?.label ?? '총평가'} value={total?.value ?? '—'} unit={total?.value ? total.unit : null} sub={total?.value ? total.sub : total?.why}>
          {#if u}<p class="ret tnum" class:up={u.tone === 'up'} class:down={u.tone === 'down'} use:tip={u.tip}>{u.label} {u.value ?? '—'}{u.value ? u.unit : ''}{#if u.value && u.sub} · {u.sub}{:else if !u.value} — {u.why}{/if}</p>{/if}
        </PhoneBig>
        <PhoneStats
          label="현금 · 위험 · 오늘"
          stats={(['cash', 'risk', 'realized'] as const).flatMap((k) => {
            const c = cellOf(k);
            return c ? [{ label: c.label, value: c.value, unit: c.unit, tone: c.tone, why: c.why, hint: [c.sub, c.tip].filter(Boolean).join('\n') || null }] : [];
          })}
        />
        <button type="button" class="act press" aria-haspopup="dialog" onclick={() => (acctOpen = true)}>계좌 상세</button>
      </section>
    {:else}
      <!-- 맨 위 띠(시안 B) — 한 줄, 칸 사이 가는 선만. 배분 도넛은 끝 칸. -->
      <section class="band" aria-label="계좌 요약">
        {#each cells as c (c.key)}
          <div class="cell">
            <span class="k" use:tip={c.tip}>{c.label}</span>
            {#if c.value !== null}
              <span class="v tnum" class:up={c.tone === 'up'} class:down={c.tone === 'down'} class:old={staleNote !== null && (c.key === 'total' || c.key === 'cash')} use:tip={c.tip}>{c.value}<small>{c.unit}</small></span>
              {#if c.key === 'risk' && bar}
                <span class="rbar" role="img" aria-label="손절 시 위험 {c.value}%{bar.warnText ? `, ${bar.warnText}(표시용)` : ''}"><i style:width="{bar.fill}%"></i>{#if bar.warn !== null}<b style:left="{bar.warn}%"></b>{/if}</span>
              {/if}
              <span class="s">{c.sub ?? ''}{#if c.key === 'risk' && bar?.warnText} · {bar.warnText}{/if}</span>
            {:else}
              <span class="v none" use:tip={c.tip}>—</span>
              <span class="s" use:tip={c.tip}>{c.why}</span>
            {/if}
            {#if c.key === 'total'}
              <button type="button" class="more" bind:this={acctBtn} aria-haspopup="dialog" aria-expanded={acctOpen} onclick={() => (acctOpen = !acctOpen)}>계좌 상세 ›</button>
            {/if}
          </div>
        {/each}
        <div class="cell alloc">
          <span class="k">배분 · 원가 기준</span>
          {#if parts.length}
            <div class="al">
              {@render allocDonut(64)}
              <ul class="legend">
                {#each parts as p (p.key)}<li><i style:background={ALLOC_TONE[p.key] ?? 'var(--ink2)'} aria-hidden="true"></i>{p.label} <span class="tnum">{p.text}</span></li>{/each}
              </ul>
            </div>
          {:else}
            <span class="s">{headClause(d.account_blank_reason ?? '배분 없음').head}</span>
          {/if}
        </div>
      </section>
      {#if acctOpen && acctBtn}
        <AnchorPopover anchor={acctBtn} label="{MARKET_WORD[market]} 계좌 상세" side="below" width={380} onclose={() => (acctOpen = false)}>
          <div class="pop"><p class="pop-t">{MARKET_WORD[market]} 계좌 상세</p><AccountDetail {market} acc={accountTopic.env?.data ?? null} {d} /></div>
        </AnchorPopover>
      {/if}
    {/if}

    {#if staleNote}<p class="note old" use:tip={staleNote.tip}>증권사 잔고가 지금 값이 아님 — {staleNote.head}</p>{/if}
    {#if d.blank_reason}
      {@const h = headClause(d.blank_reason)}
      <p class="note warn" use:tip={h.tip}>{MARKET_WORD[market]} 포트폴리오 — {h.head}</p>
    {/if}
    {#if error}<ErrorState {error} pending={loading} onretry={load} compact />{/if}

    <!-- 보유 목록 | 고른 종목 상세(PC) · 한 종목 한 행 → 시트(폰) -->
    <div class="split" class:one={viewport.narrow || current === null}>
      <section class="list" aria-label="보유">
        <div class="lh">
          <h3 class="lt">보유</h3>
          <span class="lm">{MARKET_WORD[market]}{d.holdings ? ` · ${holdingsHead(lines)}` : ''}</span>
          {#if brokerHead}<span class="src" use:tip={brokerHead.tip}>{brokerHead.text}</span>{/if}
        </div>
        {#if d.holdings === null}
          <Absent what="보유" reason={d.account_blank_reason} short={selShort ?? (viewport.narrow ? '보유 값 없음' : null)} />
        {:else if lines.length === 0}
          <p class="blank">보유 · 걸린 진입 주문 없음</p>
        {:else if viewport.narrow}
          <ul class="mlist" aria-label="보유 목록">
            {#each holdAll ? lines : lines.slice(0, HOLD_FIRST) as l (l.key)}
              {@const r = holdingRow(l)}
              <li><PhoneRow title={r.title} lead={leadOf(l.name, l.code)} line={r.line} value={r.value} valueTone={r.valueTone} note={r.note} noteTone={r.noteTone} label="{l.name} 보유 자세히" onopen={() => pick(l)} /></li>
            {/each}
          </ul>
          {#if lines.length > HOLD_FIRST}
            <PhoneMore text={holdAll ? '앞 종목만 보기' : `${lines.length - HOLD_FIRST}종목 더 보기`} onclick={() => (holdAll = !holdAll)} />
          {/if}
        {:else}
          <div class="tbl-wrap">
            <table class="tbl hold">
              <thead>
                <tr>
                  <th scope="col">종목</th>
                  <th scope="col" class="num">수량</th>
                  <th scope="col" class="num" use:tip={'보유 = 평단, 체결 전 = 진입 지정가'}>평단</th>
                  <th scope="col" class="num">현재가</th>
                  <th scope="col" class="num">평가금액</th>
                  <th scope="col" class="num" use:tip={'보유수량 × 기준가 − 증권사 매입금액(평단 대비 · 수수료 전)'}>평가손익</th>
                  <th scope="col" class="num">수익률</th>
                  <th scope="col" class="num" use:tip={'(손절가 − 현재가) ÷ 현재가 — 음수 = 손절이 아래'}>손절까지</th>
                  <th scope="col" class="num" use:tip={riskData?.rules.sector ?? '평가 비중 — 평가액 ÷ 평가된 보유 합'}>비중</th>
                </tr>
              </thead>
              <tbody>
                {#each lines as l (l.key)}
                  <!-- 행 어디를 눌러도 상세 — 키보드는 이름 단추로 같은 일을 한다. -->
                  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
                  <tr class:sel={current?.key === l.key} class:wait={!l.held} onclick={() => pick(l)}>
                    <td class="who">
                      <button type="button" class="nm" aria-pressed={current?.key === l.key} use:tip={l.nameTip} onclick={(e) => { e.stopPropagation(); pick(l); }}>{l.name}</button>
                      <span class="sub">{#if l.code}<span class="mono">{l.code}</span> · {/if}{l.strategy}{#if l.status.tone !== 'held'} · <span class="st-{l.status.tone}" use:tip={l.status.tip}>{l.status.text}</span>{/if}</span>
                    </td>
                    <td class="num tnum" use:tip={l.qty.tip}>{l.qty.text}</td>
                    <td class="num tnum" use:tip={l.price.tip}>{l.price.text}{#if l.price.limit}<span class="sub">지정가</span>{/if}</td>
                    <td class="num tnum" class:stale={l.mark.stale} use:tip={l.mark.tip}>{l.mark.text}{#if l.mark.age}<span class="sub">{l.mark.age}</span>{/if}</td>
                    <td class="num tnum">{#if l.evalAmt.text}{l.evalAmt.text}{:else if l.held}<span class="sub" use:tip={l.evalAmt.tip}>{headClause(l.evalAmt.tip ?? '').head || '—'}</span>{/if}</td>
                    {#if l.held}
                      <td class="num tnum dir-{l.pnl.dir}" use:tip={l.pnl.tip}>{l.pnl.text}</td>
                      <td class="num tnum dir-{l.pnlPct.dir}" use:tip={l.pnlPct.tip}>{l.pnlPct.text}</td>
                      <td class="num tnum" use:tip={l.toStop.tip}>{l.toStop.text || '—'}</td>
                    {:else}
                      <td class="num tnum gap" colspan="3" use:tip={l.entryGap?.tip ?? null}>{#if l.entryGap?.text}<span class="k">진입까지</span> {l.entryGap.text}{/if}</td>
                    {/if}
                    <td class="num tnum" use:tip={l.weight.tip}>{#if l.weightBp !== null}<span class="wbar" aria-hidden="true"><i style:width="{Math.min(100, l.weightBp / 100)}%"></i></span>{/if}{l.weight.text}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {/if}
      </section>

      {#if !viewport.narrow && current}
        <aside class="panel" aria-label="{current.name} 상세">
          {#key current.key}
            <div class="swap">
              <HoldingDetail {market} line={current} pos={riskPos} posWhy={riskPosWhy} onposition={openPosition} />
            </div>
          {/key}
        </aside>
      {/if}
    </div>

    {#if viewport.narrow}
      <!-- 폰 아래 구획 — 숫자 칸 한 줄, 칸을 누르면 그 구획 전부가 시트에. -->
      {@const rs = riskData?.summary ?? null}
      <section class="ph-blocks" aria-label="섹터 · 위험">
        <PhoneHead title="섹터 · 위험" />
        <PhoneStats
          label="섹터 · 위험"
          stats={[
            { label: '섹터', value: riskData ? String(riskData.sectors.length) : null, unit: '개', why: riskError ? '받지 못함' : '받는 중', onopen: () => ((block = 'sector'), (blockOpen = true)) },
            { label: '포트 베타', value: rs?.portfolio_beta != null ? rs.portfolio_beta.toFixed(2) : null, why: rs ? headClause(rs.portfolio_beta_blank_reason ?? '값 없음').head : '받는 중', onopen: () => ((block = 'risk'), (blockOpen = true)) },
          ]}
        />
      </section>
      <Sheet open={blockOpen && block !== null} onclose={() => (blockOpen = false)} label={block === 'sector' ? '섹터 · 보유' : '포트 위험'}>
        {#snippet head()}<div class="sh-head"><span class="sh-t">{block === 'sector' ? '섹터 · 보유' : '포트 위험'}</span></div>{/snippet}
        <div class="psheet">
          {#if block === 'sector'}
            <SectorSeats {market} d={riskData} error={riskError} onretry={loadRisk} />
          {:else if block === 'risk'}
            <PortfolioRisk {market} d={riskData} error={riskError} onretry={loadRisk} short={selShort} />
            <h4 class="ps-h">위험 예산</h4>
            <RiskBudgetBar budget={d.risk_budget} blank={d.account_blank_reason ?? d.blank_reason} />
            {@render sleeves()}
          {/if}
        </div>
      </Sheet>
      <Sheet open={sheetOpen && current !== null} onclose={() => (sheetOpen = false)} label="{current?.name ?? '보유'} 자세히">
        <div class="psheet">
          {#if current}<HoldingDetail {market} line={current} pos={riskPos} posWhy={riskPosWhy} phone onposition={openPosition} />{/if}
        </div>
      </Sheet>
      <Sheet open={acctOpen} onclose={() => (acctOpen = false)} label="{MARKET_WORD[market]} 계좌 상세">
        {#snippet head()}<div class="sh-head"><span class="sh-t">계좌 상세</span><span class="sh-a">{MARKET_WORD[market]}</span></div>{/snippet}
        <div class="psheet"><AccountDetail {market} acc={accountTopic.env?.data ?? null} {d} phone /></div>
      </Sheet>
    {:else}
      <!-- 섹터 · 보유 | 포트 위험 | 위험 예산 · 슬리브 원가 -->
      <div class="grid">
        <div class="c5"><SectorSeats {market} d={riskData} error={riskError} onretry={loadRisk} /></div>
        <div class="c3"><PortfolioRisk {market} d={riskData} error={riskError} onretry={loadRisk} short={selShort} /></div>
        <div class="c4">
          <Section dense id="pf-budget" title="위험 예산 · 배분" meta={d.allocation ? { tone: 'muted', text: '원가 기준' } : null}>
            <RiskBudgetBar budget={d.risk_budget} blank={d.account_blank_reason ?? d.blank_reason} />
            {@render sleeves()}
          </Section>
        </div>
      </div>
    {/if}

    {#if env}<p class="foot">{kstStamp(env.generated_at, now.minute)} 갱신</p>{/if}
  {/if}
</div>

<style>
  .pf {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--sp-16);
    min-width: 0;
  }

  /* ── 맨 위 띠: 칸 여섯, 칸 사이 가는 세로선 · 위아래 가는 선(상자 없음). ── */
  .band {
    display: grid;
    grid-template-columns: repeat(5, minmax(0, 1fr)) minmax(200px, 1.25fr);
    border-top: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
  }

  .cell {
    display: grid;
    align-content: start;
    gap: 2px;
    min-width: 0;
    padding: 12px 16px;
    border-left: 1px solid var(--line);
  }

  .cell:first-child {
    padding-left: 0;
    border-left: 0;
  }

  .cell .k {
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .cell .v {
    font: 500 var(--fs-20) / 1.3 var(--f-mono);
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .cell .v small {
    margin-left: 2px;
    font: 400 var(--fs-13) var(--f-sans);
    color: var(--ink3);
  }

  .cell .v.up {
    color: var(--up);
  }

  .cell .v.down {
    color: var(--down);
  }

  .cell .v.none,
  .cell .v.old {
    color: var(--ink3);
  }

  .cell .s {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .more {
    justify-self: start;
    margin-top: 2px;
    padding: 0;
    font: inherit;
    font-size: var(--fs-12);
    color: var(--ink2);
    background: none;
    border: 0;
    cursor: pointer;
  }

  .more:hover,
  .more[aria-expanded='true'] {
    color: var(--ink);
  }

  .more:focus-visible,
  .nm:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  /* 위험 막대 — 채움 = 손절 시 위험, 세로 눈금 = 표시용 경고선(넘어도 색을 바꾸지 않는다). */
  .rbar {
    position: relative;
    display: block;
    height: 6px;
    margin: 4px 0 2px;
    border-radius: 4px;
    background: var(--s3);
  }

  .rbar i {
    position: absolute;
    inset: 0 auto 0 0;
    border-radius: 4px;
    background: var(--ink2);
  }

  .rbar b {
    position: absolute;
    top: -3px;
    bottom: -3px;
    width: 0;
    border-left: 1px dashed var(--ink3);
  }

  .al {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-top: 2px;
  }

  .donut {
    flex: none;
  }

  .donut .track {
    fill: none;
    stroke: var(--line);
    stroke-width: 1;
  }

  .donut .arc {
    fill: none;
    stroke-width: 12;
    stroke-linecap: butt;
  }

  .legend {
    display: grid;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .legend i {
    display: inline-block;
    width: 8px;
    height: 8px;
    margin-right: 6px;
    border-radius: 2px;
  }

  .pop {
    padding: 12px 16px;
  }

  .pop-t {
    margin: 0 0 8px;
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
  }

  /* ── 보유 목록 | 고른 종목 상세 (7 : 5) ── */
  .split {
    display: grid;
    grid-template-columns: minmax(0, 7fr) minmax(380px, 5fr);
    gap: 0;
    min-width: 0;
  }

  .split.one {
    grid-template-columns: minmax(0, 1fr);
  }

  .list {
    display: grid;
    align-content: start;
    gap: 4px;
    min-width: 0;
    padding-right: 24px;
  }

  .split.one .list {
    padding-right: 0;
  }

  .lh {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 12px;
    padding-bottom: 6px;
  }

  .lt {
    margin: 0;
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
  }

  .lm,
  .src {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .src {
    margin-left: auto;
  }

  .panel {
    min-width: 0;
    padding: 16px 20px;
    border-left: 1px solid var(--line);
    background: var(--s1);
    border-radius: 0 var(--r-panel) var(--r-panel) 0;
    align-self: start;
    position: sticky;
    top: 8px;
    max-height: calc(100vh - 96px);
    overflow: auto;
  }

  /* 고른 줄이 바뀌면 상세만 살짝 들어온다(위치 이동 6px · 200ms · ease-out) — 모션 줄이기면 이동 없이 투명도만. 연출이 안 돌아도 내용은 보인다. */
  .swap {
    animation: pf-swap var(--dur-drop) var(--ease-out) both;
  }

  @keyframes pf-swap {
    from {
      opacity: 0;
      transform: translate3d(0, calc(6px * var(--m-shift)), 0);
    }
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
    padding: 6px 12px 6px 0;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    text-align: left;
    white-space: nowrap;
    border-bottom: 1px solid var(--line);
  }

  .tbl td {
    padding: 9px 12px 9px 0;
    border-bottom: 1px solid var(--line);
    vertical-align: top;
  }

  .tbl th:last-child,
  .tbl td:last-child {
    padding-right: 0;
  }

  .tbl .num {
    text-align: right;
    white-space: nowrap;
    font-family: var(--f-mono);
  }

  .hold tbody tr {
    cursor: pointer;
  }

  .hold tbody tr:hover td {
    background: var(--s1);
  }

  .hold tbody tr.sel td {
    background: var(--s2);
  }

  .hold .who {
    min-width: 9em;
    max-width: 16em;
  }

  .nm {
    display: block;
    max-width: 100%;
    padding: 0;
    font: inherit;
    font-weight: 600;
    color: var(--ink);
    text-align: left;
    background: none;
    border: 0;
    cursor: pointer;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sub {
    display: block;
    font-size: var(--fs-12);
    font-weight: 400;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .who .sub {
    font-family: var(--f-sans);
  }

  .mono {
    font-family: var(--f-mono);
  }

  .st-check {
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

  .wbar {
    display: inline-block;
    width: 40px;
    height: 4px;
    margin-right: 8px;
    vertical-align: middle;
    background: var(--s3);
    border-radius: 4px;
    overflow: hidden;
  }

  .wbar i {
    display: block;
    height: 100%;
    background: var(--ink2);
  }

  .stale {
    color: var(--ink3);
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  /* ── 섹터 · 보유 | 포트 위험 | 위험 예산 · 배분 ── */
  .grid {
    display: grid;
    grid-template-columns: repeat(12, minmax(0, 1fr));
    gap: 18px 28px;
  }

  .grid > div {
    min-width: 0;
  }

  .c5 {
    grid-column: span 5;
  }

  .c4 {
    grid-column: span 4;
  }

  .c3 {
    grid-column: span 3;
  }

  .sleeves {
    margin-top: 12px;
    font-size: var(--fs-13);
  }

  .blank,
  .foot {
    margin: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .blank {
    padding: 12px 0;
    font-size: var(--fs-14);
  }

  .note.warn,
  .note.old {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--warn);
    overflow-wrap: anywhere;
  }

  .note.old {
    color: var(--ink2);
  }

  @media (max-width: 1360px) {
    .band {
      grid-template-columns: repeat(3, minmax(0, 1fr));
    }

    .cell:nth-child(3n + 1) {
      padding-left: 0;
      border-left: 0;
    }

    .cell:nth-child(n + 4) {
      border-top: 1px solid var(--line);
    }
  }

  @media (max-width: 1100px) {
    .split {
      grid-template-columns: minmax(0, 1fr);
    }

    .list {
      padding-right: 0;
    }

    .panel {
      position: static;
      max-height: none;
      border-left: 0;
      border-top: 1px solid var(--line);
      border-radius: var(--r-panel);
      margin-top: 12px;
    }

    .grid > div {
      grid-column: 1 / -1;
    }
  }

  /* 폰(10-27 폰 문법) — 큰 숫자 하나 + 칸 줄, 보유 = 한 종목 한 행(앞 다섯 + 더 보기), 구획 = 칸 줄 → 시트. 표 · 띠는 그리지 않는다(마크업 분기). */
  @media (max-width: 760px) {
    .ph-top,
    .ph-blocks,
    .mlist {
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      min-width: 0;
      margin: 0;
      padding: 0;
      list-style: none;
    }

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

    .act {
      min-height: 44px;
      margin-top: 8px;
      border: 0;
      border-radius: var(--r-ctl);
      background: var(--s2);
      color: var(--ink);
      font: inherit;
      font-size: 15px;
      font-weight: 600;
      cursor: pointer;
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

    .psheet {
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 8px;
      padding: 0 16px 24px;
    }

    .ps-h {
      margin: 12px 0 4px;
      font-size: var(--fs-14);
      font-weight: 500;
      color: var(--ink2);
    }

    .lt {
      font-size: var(--fs-16);
    }
  }
</style>
