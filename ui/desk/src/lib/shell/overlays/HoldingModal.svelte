<script lang="ts">
  /**
   * 보유 관리 창(정민님 10-19 변경 2 — "자세한 설명은 그 기록 눌렀을 때 팝업으로 자세한 보유관리 정보가 뜨게") — 자동매매 보유 표의 한 줄을
   * 누르면. 세 서버 모델을 그대로: 로트(`ui.runtime_position.v1` — 평단 · 손익 · R · 무효선 · 손절 · 1R · 단계 · 관리 칸 · 관리 기록),
   * 매도 자리(`ui.sell_slot.v1` 그 종목 — 손절선 둘과 수량 · 호가에서 거리 · 걸린 매도 · 익절선), 판단 층(`ui.runtime_instrument.v1`
   * judge — 이 로트의 기계별 지금 상태 · 강한 저항대 판정 · 기다리는 조건). 화면은 판정 · 수를 만들지 않는다. 서버가 아직 내지 않는 값
   * (손절선마다 손익 · R, 다 나가면 시드 대비 %)은 계약 공백 줄로.
   */
  import { requestRuntime } from '../../data/client.svelte';
  import { requestJson, type RequestError } from '../../data/http';
  import { describeError, type FetchError } from '../../data/protocol';
  import type { RuntimeMarket, RuntimePositionData } from '../../data/runtime';
  import { parseSellSlots, sellSlotPath, type SellSlotEnvelope } from '../../data/sellSlot';
  import { rText } from '../../data/valuation';
  import { say } from '../../glossary';
  import { analysisPath } from '../../nav';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import JudgeTable from '../../pages/analysis/blocks/JudgeTable.svelte';
  import HoldingWorkingOrders from '../../pages/analysis/HoldingWorkingOrders.svelte';
  import ManagementLines from '../../pages/analysis/ManagementLines.svelte';
  import { orderDraft } from '../../pages/analysis/orderDraft.svelte';
  import { InstrumentQuery } from '../../pages/analysis/query.svelte';
  import { holdingState, nearestStop, slotOf } from '../../pages/auto/holdingState';
  import ThesisView from '../../pages/auto/ThesisView.svelte';
  import { decimalDirection, decimalText, markCell } from '../../pages/auto/view';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Term from '../../widgets/Term.svelte';
  import Modal from '../Modal.svelte';
  import { overlays, type OverlayEntry } from '../overlay.svelte';
  import { tip } from '../tooltip.svelte';

  let { entry, market, id, symbol, name }: { entry: OverlayEntry; market: RuntimeMarket; id: string; symbol: string | null; name: string | null } = $props();

  // ── 로트 ──
  let position = $state.raw<RuntimePositionData | null>(null);
  let posError = $state.raw<FetchError | null>(null);
  $effect(() => {
    const want = id;
    position = null;
    posError = null;
    void requestRuntime({ kind: 'position', id: want }).then((outcome) => {
      if (want !== id) return;
      if (outcome.kind === 'error') posError = outcome.error;
      else if (outcome.env.schema === 'ui.runtime_position.v1') position = outcome.env.data;
    });
  });
  const p = $derived(position?.position ?? null);

  // ── 매도 자리(그 종목) ──
  let slots = $state.raw<SellSlotEnvelope | null>(null);
  let slotFail = $state.raw<RequestError | null>(null);
  $effect(() => {
    const s = symbol;
    slots = null;
    slotFail = null;
    if (!s) return;
    void requestJson(sellSlotPath(market, s), { method: 'GET' }, parseSellSlots).then((got) => {
      if (got.ok) slots = got.value;
      else slotFail = got.error;
    });
  });
  const slotsWhy = $derived(
    !symbol
      ? '로트에 종목 기호가 없음 — 매도 자리를 묻지 못함'
      : slotFail
        ? `매도 자리를 읽지 못함 — ${slotFail.message}`
        : slots && slots.data.runtime_source.status !== 'READY'
          ? (slots.data.runtime_source.blank_reason ?? '러너 원천 준비 안 됨')
          : null,
  );
  const slot = $derived(p && slots?.data.runtime_source.status === 'READY' ? slotOf(slots.data.slots, p) : null);
  const myStops = $derived(slot && p ? slot.stops.filter((s) => s.position_id === p.position_id) : []);
  const myTps = $derived(slot && p ? slot.take_profits.filter((t) => t.position_id === p.position_id) : []);
  const near = $derived(p ? nearestStop(slot, p.position_id, slotsWhy) : null);
  const status = $derived(p && near ? holdingState(p, slot, near, slotsWhy) : null);

  // ── 판단 층(이 로트) ──
  const bot = new InstrumentQuery<{ kind: 'bot'; market: RuntimeMarket; symbol: string }>();
  $effect(() => bot.set(symbol ? { kind: 'bot', market, symbol } : null));
  const judge = $derived((bot.state.env?.data.judge ?? []).filter((r) => r.entity_kind === 'LOT' && r.entity_id === id));

  const title = $derived(`보유 관리 · ${name ?? symbol ?? p?.instrument_id ?? id}`);
  const cur = $derived(p ? markCell(p.valuation?.mark ?? null, now.ms) : null);
  const pct = (bp: number | null) => (bp === null ? '—' : `${bp > 0 ? '+' : bp < 0 ? '−' : ''}${(Math.abs(bp) / 100).toFixed(2)} %`);

  function toAnalysis(e: Event) {
    e.preventDefault();
    if (!symbol) return;
    overlays.close(entry.id);
    router.navigate(analysisPath(market, symbol));
  }

  function toTicket() {
    if (!symbol) return;
    overlays.close(entry.id);
    router.navigate(analysisPath(market, symbol));
    orderDraft.openFor(market, symbol, { stop: null, price: null });
  }

  function allRecords(e: Event) {
    overlays.open('drawer', { type: 'runtimePosition', id }, { returnFocus: e.currentTarget as HTMLElement });
  }
</script>

<Modal {entry} {title}>
  {#snippet subtitle()}
    <span class="meta">
      {#if symbol}<span class="mono">{symbol}</span>{/if}
      {#if p}
        {@const prof = p.management?.profile ?? null}
        <span>{#if prof}{say('setupFamily', prof.family, prof.family)} · {prof.undecided ? '미정' : say('tradeProfile', prof.profile, prof.profile)}{prof.grade ? ` × ${prof.grade}` : ''} · {/if}<Term domain="sleeve" code={p.sleeve} /> · <Term domain="positionPhase" code={p.phase} /> · {p.account_id}</span>
      {/if}
    </span>
  {/snippet}

  <div class="hold">
    {#if p}
      <!-- 머리 판독 한 줄 — 현재가 · 수량 · 평단 · 평가 · 1R, 아래 지금 상태(서버 판정 그대로) -->
      <div class="head">
        <dl class="kpi tnum">
          <div><dt>현재가</dt><dd class="big" class:stale={cur?.stale} use:tip={cur?.tip ?? null}>{cur?.text ?? '—'}</dd></div>
          <div><dt>수량</dt><dd>{decimalText(p.qty)}</dd></div>
          <div><dt>평단</dt><dd>{decimalText(p.avg_price)}</dd></div>
          <div>
            <dt>평가</dt>
            <dd class="dir-{decimalDirection(p.valuation?.unrealized_net ?? null)}" use:tip={p.valuation ? (p.valuation.blank_reason ?? `원가 대비 ${p.valuation.unrealized_gross ?? '—'} · 가정 청산 수수료 ${p.valuation.close_fee ?? '—'} 뺌`) : null}>
              {p.valuation?.unrealized_net ? decimalText(p.valuation.unrealized_net) : '—'} · {pct(p.valuation?.unrealized_net_bp_of_cost ?? null)} · {rText(p.valuation?.r_multiple_bp ?? null) ?? 'R —'}
            </dd>
          </div>
          <div><dt>1R</dt><dd>{decimalText(p.initial_risk_1r)}</dd></div>
        </dl>
        {#if status}<p class="now" use:tip={status.tip}>{status.text}</p>{/if}
      </div>

      <section class="sec" aria-label="손절 줄">
        <h3>손절 줄 <span class="dim">올리기만</span></h3>
        <table class="tbl tnum">
          <tbody>
            <tr>
              <td class="lbl h">H 손절</td>
              <td class="num">{p.initial_stop ? decimalText(p.initial_stop) : '—'} → <b>{p.stop ? decimalText(p.stop) : '—'}</b></td>
              <td class="dim">최초 → 지금</td>
              <td></td>
            </tr>
            <tr>
              <td class="lbl x">X 무효</td>
              <td class="num" use:tip={p.x === null ? p.x_blank_reason : null}>{p.x !== null ? decimalText(p.x) : '—'}</td>
              <td class="dim">종가 기준</td>
              <td></td>
            </tr>
            {#if slot}
              {#each myStops as s (s.kind)}
                <tr>
                  <td class="lbl">{say('sellSlotStopKind', s.kind, s.kind)}</td>
                  <td class="num"><b>{decimalText(s.price)}</b> · {decimalText(s.qty)}주</td>
                  <td class="dim" use:tip={s.distance_bp === null ? s.distance_bp_blank_reason : `매수 1호가 ${slot.bid?.price ?? '—'} 에서`}>{s.distance_bp === null ? '거리 없음' : `호가에서 ${pct(-s.distance_bp)}`}</td>
                  <td>{#if s.near}<span class="warn">가까움</span>{/if}</td>
                </tr>
              {:else}
                <tr><td colspan="4" class="dim">매도 자리에 이 로트의 손절선 없음</td></tr>
              {/each}
            {/if}
          </tbody>
        </table>
        {#if !slot}
          {#if slotsWhy}<p class="dim">{slotsWhy}</p>{:else}<SkLines lines={2} label="매도 자리" since={null} />{/if}
        {/if}
        <ContractGap field="손절선마다 나가면 손익 · R" reason="ui.sell_slot.v1 stops[] 에 at_line(손익 · 수수료 · R) 없음 — 정민님 10-19 변경 2, 백엔드 몫" compact />
        <ContractGap field="다 나가면 손익(시드 대비 %)" reason="로트 행 · 매도 자리에 계좌 NAV 대비 손절 손실 칸 없음 — 주문 창의 같은 숫자는 새 주문 미리보기(ui.order_preview risk)에만" compact />
        <ContractGap field="보유 관리 창 안 손절 · 익절 줄 편집(▲▼ · 수량 · 줄 더하기 · 적용)" reason="보유 로트의 손절 · 익절 줄을 바꾸는 쓰기 계약 없음 — 새 주문 · 정정은 주문 창(ui.order_preview · 명령 표면)만" compact />
      </section>

      <section class="sec" aria-label="익절 줄 · 걸린 매도">
        <h3>익절 줄 · 걸린 매도</h3>
        {#if slot}
          <table class="tbl tnum">
            <tbody>
              {#each myTps as t (t.kind)}
                <tr>
                  <td class="lbl tp">{say('sellSlotTpKind', t.kind, t.kind)}</td>
                  <td class="num"><b>{decimalText(t.line)}</b> · 닿으면 {decimalText(t.qty_on_touch)}주</td>
                  <td class="dim">{t.status ? say('sellSlotTpStatus', t.status, t.status) : (t.status_blank_reason ?? '')}</td>
                </tr>
              {/each}
              {#if p.tp_lines?.tp2}<tr><td class="lbl tp">TP2</td><td class="num"><b>{decimalText(p.tp_lines.tp2)}</b></td><td class="dim">강한 저항대 판단 대상</td></tr>{/if}
              <tr>
                <td class="lbl">걸린 매도</td>
                <td class="num" colspan="2">
                  {#if slot.order}
                    {say('sellSlotOrderKind', slot.order.kind, slot.order.kind)} · {slot.order.price ? decimalText(slot.order.price) : '시장가'} · {decimalText(slot.order.qty)}주{slot.order.filled !== '0' ? ` (체결 ${decimalText(slot.order.filled)}주)` : ''} · {say('sellSlotVenueState', slot.order.venue_state, slot.order.venue_state)}
                  {:else if slot.state === null}
                    <span class="dim">{slot.state_blank_reason ?? '걸린 주문을 읽지 못함'}</span>
                  {:else}
                    <span class="dim">없음</span>
                  {/if}
                </td>
              </tr>
            </tbody>
          </table>
        {:else if slotsWhy}
          <p class="dim">{slotsWhy}</p>
        {/if}
      </section>

      {#if symbol}
        <section class="sec" aria-label="걸린 주문">
          <h3>걸린 주문</h3>
          <HoldingWorkingOrders {market} account={p.account_id} instrument={p.instrument_id} {symbol} />
        </section>
      {/if}

      <section class="sec" aria-label="관리">
        <h3>관리</h3>
        <ManagementLines lot={p} />
      </section>

      <section class="sec" aria-label="판단 층">
        <h3>판단 층</h3>
        {#if bot.state.env}
          <JudgeTable rows={judge} why={bot.state.env.data.judge_blank_reason} positions={[p]} />
        {:else if bot.state.error}
          <p class="dim">러너 판단 층을 읽지 못함 — {describeError(bot.state.error)}</p>
        {:else}
          <SkLines lines={2} label="판단 층" since={bot.state.since} />
        {/if}
      </section>

      <section class="sec" aria-label="관리 기록">
        <h3>관리 기록 <span class="dim" use:tip={'포지션 관리가 마지막으로 반영한 기준가(관리 입력 — 현재가와 다를 수 있음)'}>관리 기준가 {p.mark ? decimalText(p.mark) : '—'}</span></h3>
        <ThesisView thesis={p.thesis} />
      </section>

      <p class="links">
        {#if symbol}
          <a href={router.href(analysisPath(market, symbol))} onclick={toAnalysis}>종목분석</a>
          <button type="button" onclick={toTicket}>주문 창</button>
        {/if}
        <button type="button" onclick={allRecords}>기록 전부</button>
      </p>
    {:else if posError}
      <p class="dim">로트를 읽지 못함 — {describeError(posError)}</p>
    {:else}
      <SkLines lines={6} label="보유 관리" since={null} />
    {/if}
  </div>
</Modal>

<style>
  .meta {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .hold {
    display: grid;
    gap: 0;
    min-width: 0;
    font-size: var(--fs-13);
  }

  .head {
    display: grid;
    gap: 6px;
    padding-bottom: 10px;
  }

  .kpi {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 22px;
    margin: 0;
  }

  .kpi div {
    display: flex;
    align-items: baseline;
    gap: 6px;
  }

  .kpi dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .kpi dd {
    margin: 0;
    font-family: var(--f-mono);
    color: var(--ink);
  }

  .kpi dd.big {
    font-size: var(--fs-16);
    font-weight: 600;
  }

  .now {
    font-weight: 600;
    color: var(--pt);
  }

  .sec {
    display: grid;
    gap: 4px;
    min-width: 0;
    padding: 10px 0;
    border-top: 1px solid var(--line);
  }

  h3 {
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink);
  }

  .tbl {
    width: 100%;
    border-collapse: collapse;
  }

  .tbl td {
    padding: 4px 10px 4px 0;
    border-bottom: 1px solid var(--line);
    vertical-align: baseline;
  }

  .tbl tr:last-child td {
    border-bottom: 0;
  }

  .tbl .num {
    font-family: var(--f-mono);
  }

  .lbl {
    width: 7em;
    font-weight: 600;
    white-space: nowrap;
  }

  .lbl.h {
    color: var(--warn);
  }

  .lbl.x {
    color: var(--ink2);
  }

  .lbl.tp {
    color: var(--pt);
  }

  .dim {
    font-size: var(--fs-12);
    font-weight: 400;
    color: var(--ink3);
  }

  .warn {
    font-size: var(--fs-12);
    font-weight: 600;
    color: var(--warn);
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

  .links {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 20px;
    padding-top: 10px;
    border-top: 1px solid var(--line);
    font-size: var(--fs-13);
  }

  .links a,
  .links button {
    min-height: 32px;
    color: var(--ink2);
    text-decoration: underline;
    text-decoration-color: var(--line2);
    text-underline-offset: 3px;
  }

  .links a::after,
  .links button::after {
    content: ' →';
  }
</style>
