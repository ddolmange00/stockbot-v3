<script lang="ts">
  /**
   * 포지션 창(정민님 10-22 — "포지션 눌렀을 때 팝업으로 시나리오, 분할매수 가격 익절 손절 무효화 가격 차트 등등 정보 간단하게 진짜
   * 보여져야 할 거만 … 종목분석으로 넘어가게도 해"). 폰은 전체 시트(Modal). 값은 서버 그대로:
   * - 머리: 증권사 잔고 행(평단 · 현재가 · 평가손익 · 수익률 — 연 줄이 넘겨 준 것), 없으면 러너 로트 값과 그 까닭.
   * - 시나리오 · 분할매수 · 익절 · 손절 · 무효화 = `ui.runtime_position.v1` `position.lines`(그 전 서버면 로트의 손절 · 익절선 · X).
   * - 차트 = 종목 빠른 보기(`quick`)의 최근 일봉 + 위 줄들의 가격선.
   * 판정 · 점수는 만들지 않는다. 기록 전부는 로트 드로어(맨 아래 작은 단추).
   */
  import { demandTopics, desk, requestRuntime } from '../../data/client.svelte';
  import { describeError, type FetchError } from '../../data/protocol';
  import type { BrokerHolding, RuntimeMarket, RuntimePositionData } from '../../data/runtime';
  import { say } from '../../glossary';
  import { analysisPath } from '../../nav';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import CandleChart, { type Level } from '../../pages/analysis/CandleChart.svelte';
  import { InstrumentQuery } from '../../pages/analysis/query.svelte';
  import { priceText } from '../../pages/analysis/view';
  import { agoText } from '../../pages/auto/holdings';
  import { decimalDirection, markCell } from '../../pages/auto/view';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Modal from '../Modal.svelte';
  import { overlays, type OverlayEntry } from '../overlay.svelte';
  import { tip } from '../tooltip.svelte';
  import { purposeOf } from '../../pages/auto/orderBook';
  import { headClause } from '../../blank';
  import { viewport } from '../viewport.svelte';

  let {
    entry,
    market,
    id,
    symbol,
    name,
    broker = null,
    brokerWhy = null,
  }: {
    entry: OverlayEntry;
    market: RuntimeMarket;
    id: string;
    symbol: string | null;
    name: string | null;
    broker?: BrokerHolding | null;
    brokerWhy?: string | null;
  } = $props();

  let position = $state.raw<RuntimePositionData | null>(null);
  let posError = $state.raw<FetchError | null>(null);
  function loadPosition(want: string) {
    position = null;
    posError = null;
    void requestRuntime({ kind: 'position', id: want }).then((outcome) => {
      if (want !== id) return;
      if (outcome.kind === 'error') posError = outcome.error;
      else if (outcome.env.schema === 'ui.runtime_position.v1') position = outcome.env.data;
    });
  }
  $effect(() => loadPosition(id));
  const p = $derived(position?.position ?? null);

  // 걸린 주문(예약 매수 · 미체결 주문) — 계좌 주제(스트림)의 그 로트 줄. 로트 상세(요청 때 읽음)를 기다리지 않는다(정민님 10-23 "예약매수는 포지션 눌렀을 때").
  $effect(() => demandTopics(`holding-${id}`, [market === 'KR' ? 'runtimeAccountKr' : 'runtimeAccountUs']));
  const acct = $derived((market === 'KR' ? desk.runtimeAccountKr : desk.runtimeAccountUs).env?.data ?? null);
  const working = $derived(
    (acct?.open_orders ?? [])
      .filter((r) => r.position_id === id || (r.position_id == null && symbol !== null && r.symbol === symbol))
      .map((r) => ({
        key: String(r.intent_id ?? ''),
        side: String(r.side ?? ''),
        qty: typeof r.qty === 'string' ? r.qty : null,
        filled: typeof r.filled === 'string' ? r.filled : null,
        limit: typeof r.limit_price === 'string' ? r.limit_price : null,
        state: typeof r.state === 'string' ? r.state : null,
        purpose: purposeOf(
          typeof r.intent_id === 'string' ? r.intent_id : null,
          typeof r.side === 'string' ? r.side : null,
          typeof r.purpose === 'string' ? r.purpose : null,
          typeof r.adopted === 'boolean' ? r.adopted : null,
        ),
        reserved: (acct?.reservations ?? []).find((x) => x.reservation_id === r.intent_id)?.amount,
      })),
  );
  const lines = $derived(p?.lines ?? null);

  const quick = new InstrumentQuery<{ kind: 'quick'; market: RuntimeMarket; symbol: string }>();
  $effect(() => quick.set(symbol ? { kind: 'quick', market, symbol } : null));
  // 일봉 색인이 데워지는 중이면 잠시 뒤 다시 묻는다(20번까지 — SymbolQuick 과 같은 규칙).
  let retries = 0;
  $effect(() => {
    const d = quick.state.env?.data ?? null;
    if (!symbol || !d || d.mini.completeness === 'COMPLETE' || retries >= 20) return;
    const want = { kind: 'quick' as const, market, symbol };
    const timer = setTimeout(() => {
      retries += 1;
      quick.reload(want);
    }, 1500);
    return () => clearTimeout(timer);
  });
  const bars = $derived(quick.state.env?.data.mini.bars ?? null);
  const barsWhy = $derived(symbol ? (quick.state.env?.data.mini.bars_blank_reason ?? null) : '로트에 종목 기호가 없음');

  const LEG_WORD: Record<string, string> = { PLANNED: '계획', WORKING: '주문 걸림', FILLED: '체결', WITHDRAWN_BELOW_STOP: '취소 · 손절 아래', ENDED: '끝남' };
  const TP_WORD: Record<string, string> = { RESTING: '주문 걸림', WAITING: '기다림', NEAR_STOP: '손절 가까움 — 거둠', FILLED: '체결' };
  const STOP_WORD: Record<string, string> = { STOP: '손절', BREAKEVEN: '본절' };

  const qtyText = (v: string) => `${priceText(v)}주`;
  const pctText = (v: string | null) => (v === null ? '' : `${decimalDirection(v) === 'up' ? '+' : ''}${priceText(v)}%`);
  /** 원화 금액은 원 단위까지만(글자만 — 값은 서버 그대로). */
  const money = (v: string) => (market === 'KR' && v.includes('.') ? priceText(String(Math.round(Number(v)))) : priceText(v));
  const signedPrice = (v: string) => (decimalDirection(v) === 'up' ? `+${money(v)}` : money(v));

  /** 시나리오 한 줄 — 전략 · 셋업 · 단타/스윙(서버 관리 프로필). */
  const scenario = $derived.by(() => {
    if (!p) return null;
    const prof = p.management?.profile ?? null;
    return [
      say('strategy', p.strategy, p.strategy),
      prof ? say('setupFamily', prof.family, prof.family) : null,
      prof ? (prof.undecided ? '단타/스윙 미정' : say('tradeProfile', prof.profile, prof.profile)) : null,
    ]
      .filter(Boolean)
      .join(' · ');
  });

  /**
   * 이 종목의 계좌 손익 묶음 행(서버 `pnl.holdings[]`, 10-28 — 보유수량 × 기준가 − 매입금액: 포트폴리오 위 칸 · 보유 표 열과 같은 값). 같은
   * 종목 로트가 여럿이면 종목 합.
   */
  const pnlRow = $derived.by(() => {
    const rows = acct?.pnl?.holdings ?? [];
    const sym = (s: string | null | undefined) => (s ?? '').replace('/', '.').toUpperCase();
    return rows.find((r) => (p && r.instrument_id === p.instrument_id) || (symbol !== null && sym(r.symbol) === sym(symbol))) ?? null;
  });
  /**
   * 머리 수 — 평가손익 · 수익률 · 기준가는 계좌 손익 묶음 행(그 값만 — 증권사 행 손익 · 러너 로트 손익으로 메우지 않는다, 10-28), 수량 · 평단은
   * 증권사 잔고 행, 없으면 러너 로트(그 까닭 툴팁).
   */
  const head = $derived.by(() => {
    const pnlWhy = pnlRow ? pnlRow.blank_reason : (acct?.pnl_blank_reason ?? '계좌 손익 묶음에 이 종목 행 없음');
    const pnl = pnlRow?.unrealized ?? null;
    const pct = pctText(pnlRow?.unrealized_pct ?? null);
    if (broker) {
      return {
        source: `증권사 잔고${broker.as_of ? ` · ${agoText(broker.as_of, now.ms)}` : ''}`,
        qty: broker.qty !== null ? `${broker.qty}주` : '—',
        avg: priceText(broker.avg_price),
        price: priceText(pnlRow?.mark_price ?? broker.price),
        pnl,
        pct,
        tip: pnl === null ? pnlWhy : null,
      };
    }
    if (!p) return null;
    const c = markCell(p.valuation?.mark ?? null, now.ms);
    return {
      source: '러너 장부',
      qty: qtyText(p.qty),
      avg: priceText(p.avg_price),
      price: pnlRow?.mark_price ? priceText(pnlRow.mark_price) : c.text,
      pnl,
      pct,
      tip: [`증권사 잔고 행 없음 — ${brokerWhy ?? '이 창을 연 줄이 넘기지 않음'}`, pnl === null ? pnlWhy : null].filter(Boolean).join(' · '),
    };
  });

  /** 분할매수 차수 — 서버 줄, 없으면(그 전 서버) 빈 목록 + 까닭. */
  const legs = $derived(lines?.legs ?? []);
  const tps = $derived(
    lines && lines.tp_lines.length ? lines.tp_lines.map((t) => ({ key: `tp${t.n}`, price: t.price, qty: t.qty, word: t.status ? TP_WORD[t.status] : '' })) : p?.tp_lines ? [p.tp_lines.tp1, p.tp_lines.tp2].flatMap((x, i) => (x ? [{ key: `tp${i + 1}`, price: x, qty: null, word: '' }] : [])) : [],
  );
  const stops = $derived(
    lines ? lines.stop_lines.map((s) => ({ key: `st${s.n}`, price: s.price, qty: s.qty, word: STOP_WORD[s.state] ?? s.state, pnl: s.pnl_at_line })) : p?.stop ? [{ key: 'st', price: p.stop, qty: null, word: '손절', pnl: null }] : [],
  );
  const invalid = $derived(lines?.invalidation ? { price: lines.invalidation.price, judged: lines.invalidation.judged } : p?.x ? { price: p.x, judged: null } : null);
  const invalidWhy = $derived(lines ? lines.invalidation_blank_reason : (p?.x_blank_reason ?? null));

  const levels = $derived.by((): Level[] => {
    if (!p) return [];
    const out: Level[] = [{ key: 'avg', price: broker?.avg_price ?? p.avg_price, label: `평단 ${priceText(broker?.avg_price ?? p.avg_price)}`, tone: 'avg' }];
    for (const l of legs) if (l.state === 'PLANNED' || l.state === 'WORKING') out.push({ key: `leg${l.n}`, price: l.price, label: `${l.n}차 ${priceText(l.price)}`, tone: 'leg' });
    for (const t of tps) out.push({ key: t.key, price: t.price, label: `익절 ${priceText(t.price)}`, tone: 'target' });
    for (const s of stops) out.push({ key: s.key, price: s.price, label: `${s.word} ${priceText(s.price)}`, tone: 'stop' });
    if (invalid) out.push({ key: 'x', price: invalid.price, label: `무효화 ${priceText(invalid.price)}`, tone: 'near' });
    return out;
  });

  function toAnalysis() {
    if (!symbol) return;
    overlays.close(entry.id);
    router.navigate(analysisPath(market, symbol));
  }

  function allRecords(e: Event) {
    overlays.open('drawer', { type: 'runtimePosition', id }, { returnFocus: e.currentTarget as HTMLElement });
  }
</script>

<Modal {entry} title={name ?? symbol ?? p?.instrument_id ?? '포지션'}>
  {#snippet subtitle()}
    <span class="meta">{#if symbol}<span class="mono">{symbol}</span>{/if}{#if scenario}<span>{scenario}</span>{/if}</span>
  {/snippet}

  <div class="pos">
    {#if head}
      <div class="head" use:tip={head.tip}>
        <p class="pnl tnum dir-{decimalDirection(head.pnl)}">{head.pnl ? signedPrice(head.pnl) : '—'}{#if head.pct}<span class="pct">{head.pct}</span>{/if}</p>
        <dl class="kv tnum">
          <div><dt>수량</dt><dd>{head.qty}</dd></div>
          <div><dt>평단</dt><dd>{head.avg}</dd></div>
          <div><dt>현재가</dt><dd>{head.price || '—'}</dd></div>
        </dl>
        <p class="src">{head.source}</p>
      </div>
    {/if}
    {#if posError && viewport.narrow}
      <!-- 폰: 오류 문장은 머리말만(원천 · id 가 섞인 설명 전체는 툴팁), 다시 단추는 44px. -->
      {@const e = headClause(describeError(posError))}
      <p class="why" use:tip={e.tip}>분할매수 · 익절 · 손절 줄을 못 받음 — {e.head} <button type="button" class="link small" onclick={() => loadPosition(id)}>다시</button></p>
    {:else if posError}
      <p class="why">분할매수 · 익절 · 손절 줄을 못 받음 — {describeError(posError)} <button type="button" class="link small" onclick={() => loadPosition(id)}>다시</button></p>
    {:else if !p}
      <SkLines lines={3} />
    {/if}

    <section class="sec first" aria-label="걸린 주문">
      <h3>걸린 주문</h3>
      {#if acct === null}
        <SkLines lines={1} />
      {:else if working.length}
        <ul class="rows tnum">
          {#each working as w (w.key)}
            <li>
              <span class="k side-{w.side}">{say('side', w.side, w.side)}</span><span class="v">{w.limit ? priceText(w.limit) : '시장가'}</span><span class="q">{w.qty ? qtyText(w.qty) : ''}{#if w.filled && /[1-9]/.test(w.filled)} · 체결 {qtyText(w.filled)}{/if}</span><span class="w">{w.purpose ? say('orderPurpose', w.purpose, w.purpose) : ''}{w.state ? ` · ${say('orderState', w.state, w.state)}` : ''}{#if typeof w.reserved === 'string'} · 묶인 돈 {money(w.reserved)}{/if}</span>
            </li>
          {/each}
        </ul>
      {:else}
        <p class="why">걸린 주문 없음</p>
      {/if}
    </section>

    <section class="chart" aria-label="차트">
      {#if bars && bars.length}
        <CandleChart {bars} {levels} formingLast={quick.state.env?.data.mini.forming_last ?? false} height={180} interactive={false} initialSpan={60} label="{symbol ?? ''} 최근 일봉 {bars.length}개" />
      {:else if barsWhy}
        <p class="why">차트 — {barsWhy}</p>
      {:else}
        <SkLines lines={4} />
      {/if}
    </section>

    {#if p}
      {#if lines === null && p.lines_blank_reason}<p class="why">줄 계획 — {p.lines_blank_reason}</p>{/if}

      <section class="sec" aria-label="분할매수">
        <h3>분할매수</h3>
        {#if legs.length}
          <ul class="rows tnum">
            {#each legs as l (l.n)}
              <li class:done={l.state === 'FILLED'} class:off={l.state === 'WITHDRAWN_BELOW_STOP' || l.state === 'ENDED'}>
                <span class="k">{l.n}차</span><span class="v">{priceText(l.price)}</span><span class="q">{qtyText(l.qty)}</span><span class="w">{LEG_WORD[l.state] ?? l.state}</span>
              </li>
            {/each}
          </ul>
        {:else}
          <p class="why">{lines ? '분할매수 차수 없음' : '서버가 차수 줄을 아직 내지 않음'}</p>
        {/if}
      </section>

      <section class="sec" aria-label="익절">
        <h3>익절</h3>
        {#if tps.length}
          <ul class="rows tnum">
            {#each tps as t (t.key)}
              <li><span class="k">{t.key.toUpperCase()}</span><span class="v up">{priceText(t.price)}</span><span class="q">{t.qty ? qtyText(t.qty) : ''}</span><span class="w">{t.word}</span></li>
            {/each}
          </ul>
        {:else}
          <p class="why">{p.tp_lines_blank_reason ?? '익절선 없음'}</p>
        {/if}
      </section>

      <section class="sec" aria-label="손절">
        <h3>손절</h3>
        {#if stops.length}
          <ul class="rows tnum">
            {#each stops as s (s.key)}
              <li use:tip={s.pnl ? `이 줄에서 나가면 ${signedPrice(s.pnl)}` : null}><span class="k">{s.word}</span><span class="v down">{priceText(s.price)}</span><span class="q">{s.qty ? qtyText(s.qty) : ''}</span><span class="w">{s.pnl ? signedPrice(s.pnl) : ''}</span></li>
            {/each}
          </ul>
        {:else}
          <p class="why">러너 로트에 걸린 손절 없음</p>
        {/if}
      </section>

      <section class="sec" aria-label="무효화">
        <h3>무효화 <span class="dim">종가 기준</span></h3>
        {#if invalid}
          <ul class="rows tnum">
            <li><span class="k">X</span><span class="v">{priceText(invalid.price)}</span><span class="q"></span><span class="w">{invalid.judged ? `${invalid.judged.date} 종가 ${priceText(invalid.judged.price)} · ${invalid.judged.broken ? '깨짐' : '유지'}` : ''}</span></li>
          </ul>
        {:else}
          <p class="why">{invalidWhy ?? '무효선 없음'}</p>
        {/if}
      </section>
    {/if}
  </div>

  {#snippet footer()}
    <div class="foot">
      <button type="button" class="link small" onclick={allRecords}>로트 기록 전체</button>
      <button type="button" class="btn pri go" disabled={!symbol} onclick={toAnalysis}>종목 분석</button>
    </div>
  {/snippet}
</Modal>

<style>
  .meta {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .pos {
    display: grid;
    gap: 16px;
    min-width: 0;
    font-size: var(--fs-14);
  }

  .head {
    display: grid;
    gap: 8px;
  }

  .pnl {
    margin: 0;
    font: 700 var(--fs-24) / 1.2 var(--f-mono);
    color: var(--ink);
  }

  .pct {
    margin-left: 8px;
    font-size: var(--fs-16);
    font-weight: 400;
  }

  .kv {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 24px;
    margin: 0;
  }

  .kv div {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }

  .kv dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .kv dd {
    margin: 0;
    font-family: var(--f-mono);
    color: var(--ink);
  }

  .src {
    margin: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .sec.first {
    padding-top: 0;
    border-top: 0;
  }

  .side-BUY {
    color: var(--up);
  }

  .side-SELL {
    color: var(--down);
  }

  .chart {
    min-width: 0;
  }

  .sec {
    display: grid;
    gap: 8px;
    min-width: 0;
    padding-top: 16px;
    border-top: 1px solid var(--line);
  }

  h3 {
    margin: 0;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink2);
  }

  .dim {
    font-weight: 400;
    color: var(--ink3);
  }

  .rows {
    display: grid;
    gap: 4px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .rows li {
    display: grid;
    grid-template-columns: 56px minmax(0, 1fr) auto minmax(0, 1.2fr);
    align-items: baseline;
    gap: 8px;
  }

  .rows .k {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .rows .v {
    font-family: var(--f-mono);
    color: var(--ink);
  }

  .rows .q {
    font-family: var(--f-mono);
    color: var(--ink2);
    text-align: right;
  }

  .rows .w {
    font-size: var(--fs-12);
    color: var(--ink3);
    text-align: right;
  }

  .rows li.done .w {
    color: var(--ink2);
  }

  .rows li.off {
    opacity: 0.55;
  }

  .up,
  .dir-up {
    color: var(--up);
  }

  .down,
  .dir-down {
    color: var(--down);
  }

  .why {
    margin: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
  }

  .small {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .small {
    padding: 0;
    border: 0;
    background: none;
    font: inherit;
    font-size: var(--fs-12);
    cursor: pointer;
  }

  .go {
    min-width: 128px;
    height: 36px;
    padding: 0 16px;
    border: 1px solid var(--ink);
    border-radius: var(--r-ctl);
    background: var(--ink);
    font: inherit;
    font-weight: 600;
    color: var(--bg);
    cursor: pointer;
  }

  .go:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .go:focus-visible,
  .small:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  @media (max-width: 760px) {
    .go {
      flex: 1;
      min-height: 44px;
    }

    /* 폰(정민님 10-26 폰 문법) — 글자 13px 하한 · 줄 한 칸을 두 줄로(이름 · 가격 · 수량 / 상태 글), 단추 44px. */
    .pos {
      --fs-12: 13px;
      font-size: 15px;
    }

    .meta {
      font-size: 13px;
    }

    h3 {
      font-size: 15px;
      color: var(--ink);
    }

    .rows {
      gap: 0;
    }

    .rows li {
      grid-template-columns: 48px minmax(0, 1fr) auto;
      gap: 2px 10px;
      padding: 8px 0;
      border-bottom: 1px solid var(--line);
    }

    .rows li:last-child {
      border-bottom: 0;
    }

    .rows .v {
      font-size: 16px;
    }

    .rows .w {
      grid-column: 2 / -1;
      text-align: left;
    }

    .rows .w:empty {
      display: none;
    }

    .small {
      min-height: 44px;
      font-size: 15px;
    }
  }
</style>
