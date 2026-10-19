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

  const title = $derived(`보유 관리 — ${name ?? symbol ?? p?.instrument_id ?? id}`);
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
      {#if symbol}<span class="mono">{market} {symbol}</span>{/if}
      {#if p}<span><Term domain="sleeve" code={p.sleeve} /> · <Term domain="positionPhase" code={p.phase} /></span>{/if}
      {#if status}<b use:tip={status.tip}>{status.text}</b>{/if}
    </span>
  {/snippet}

  <div class="hold">
    {#if p}
      <section aria-label="로트">
        <dl class="kv tnum">
          <div><dt>수량 · 평단</dt><dd>{decimalText(p.qty)}주 · {decimalText(p.avg_price)}</dd></div>
          <div><dt>현재</dt><dd class:stale={cur?.stale} use:tip={cur?.tip ?? null}>{cur?.text ?? '—'}</dd></div>
          <div>
            <dt>평가 손익</dt>
            <dd class="dir-{decimalDirection(p.valuation?.unrealized_net ?? null)}" use:tip={p.valuation ? (p.valuation.blank_reason ?? `원가 대비 ${p.valuation.unrealized_gross ?? '—'} · 가정 청산 수수료 ${p.valuation.close_fee ?? '—'} 뺌`) : null}>
              {p.valuation?.unrealized_net ? decimalText(p.valuation.unrealized_net) : '—'} · {pct(p.valuation?.unrealized_net_bp_of_cost ?? null)} · {rText(p.valuation?.r_multiple_bp ?? null) ?? 'R —'}
            </dd>
          </div>
          <div><dt>무효선 X(종가)</dt><dd use:tip={p.x === null ? p.x_blank_reason : null}>{p.x !== null ? decimalText(p.x) : '—'}</dd></div>
          <div><dt>하드 손절 H(최초 → 지금)</dt><dd>{p.initial_stop ? decimalText(p.initial_stop) : '—'} → {p.stop ? decimalText(p.stop) : '—'}</dd></div>
          <div><dt>1R</dt><dd>{decimalText(p.initial_risk_1r)}</dd></div>
          <div><dt>관리 기준가</dt><dd use:tip={'포지션 관리가 마지막으로 반영한 기준가(관리 입력 — 현재가와 다를 수 있음)'}>{p.mark ? decimalText(p.mark) : '—'}</dd></div>
        </dl>
      </section>

      <section aria-label="손절선 · 매도 자리">
        <h3>손절선 · 걸린 매도 · 익절선 <span class="dim">매도 자리(서버)</span></h3>
        {#if slot}
          <ul class="lines tnum">
            {#each myStops as s (s.kind)}
              <li>
                <span class="k">{say('sellSlotStopKind', s.kind, s.kind)}</span>
                <b>{decimalText(s.price)}</b> · {decimalText(s.qty)}주
                <span class="dim" use:tip={s.distance_bp === null ? s.distance_bp_blank_reason : `매수 1호가 ${slot.bid?.price ?? '—'} 에서`}>{s.distance_bp === null ? '거리 없음' : `호가에서 ${pct(-s.distance_bp)}`}</span>
                {#if s.near}<span class="warn">손절선 가까움</span>{/if}
              </li>
            {:else}
              <li class="dim">이 로트의 손절선 없음</li>
            {/each}
          </ul>
          <ContractGap field="손절선마다 나가면 손익 · R" reason="ui.sell_slot.v1 stops[] 에 at_line(손익 · 수수료 · R) 없음 — 정민님 10-19 변경 2, 백엔드 몫" compact />
          <ContractGap field="다 나가면 손익(시드 대비 %)" reason="로트 행 · 매도 자리에 계좌 NAV 대비 손절 손실 칸 없음 — 주문 창의 같은 숫자는 새 주문 미리보기(ui.order_preview risk)에만" compact />
          <p class="line">
            <span class="k">걸린 매도</span>
            {#if slot.order}
              {say('sellSlotOrderKind', slot.order.kind, slot.order.kind)} · {slot.order.price ? decimalText(slot.order.price) : '시장가'} · {decimalText(slot.order.qty)}주{slot.order.filled !== '0' ? ` (체결 ${decimalText(slot.order.filled)}주)` : ''} · {say('sellSlotVenueState', slot.order.venue_state, slot.order.venue_state)}
            {:else if slot.state === null}
              <span class="dim">{slot.state_blank_reason ?? '걸린 주문을 읽지 못함'}</span>
            {:else}
              없음
            {/if}
          </p>
          <ul class="lines tnum">
            {#each myTps as t (t.kind)}
              <li>
                <span class="k">{say('sellSlotTpKind', t.kind, t.kind)}</span>
                <b>{decimalText(t.line)}</b> · 닿으면 {decimalText(t.qty_on_touch)}주
                <span class="dim">{t.status ? say('sellSlotTpStatus', t.status, t.status) : (t.status_blank_reason ?? '')}</span>
              </li>
            {/each}
            {#if p.tp_lines?.tp2}<li><span class="k">TP2</span> <b>{decimalText(p.tp_lines.tp2)}</b> <span class="dim">그림만 — 강한 저항대 판단의 대상</span></li>{/if}
          </ul>
        {:else if slotsWhy}
          <p class="dim">{slotsWhy}</p>
        {:else}
          <SkLines lines={2} label="매도 자리" since={null} />
        {/if}
      </section>

      {#if symbol}
        <section aria-label="걸린 주문">
          <HoldingWorkingOrders {market} account={p.account_id} instrument={p.instrument_id} {symbol} />
        </section>
      {/if}

      <section aria-label="관리">
        <h3>관리 <span class="dim">프로필 · 강한 저항대 · 급등 · 재매수 — 러너 기록 그대로</span></h3>
        <ManagementLines lot={p} />
      </section>

      <section aria-label="판단">
        <h3>판단 층 — 이 로트 <span class="dim">강한 저항대 판정 · 기다리는 조건</span></h3>
        {#if bot.state.env}
          <JudgeTable rows={judge} why={bot.state.env.data.judge_blank_reason} positions={[p]} />
        {:else if bot.state.error}
          <p class="dim">러너 판단 층을 읽지 못함 — {describeError(bot.state.error)}</p>
        {:else}
          <SkLines lines={2} label="판단 층" since={bot.state.since} />
        {/if}
      </section>

      <section aria-label="관리 기록">
        <h3>관리 기록</h3>
        <ThesisView thesis={p.thesis} />
      </section>

      <p class="links">
        {#if symbol}
          <a href={router.href(analysisPath(market, symbol))} onclick={toAnalysis}>종목분석 →</a>
          <button type="button" onclick={toTicket}>주문 창 →</button>
        {/if}
        <button type="button" onclick={allRecords}>기록 전부(체결 · 근거 · 원문) →</button>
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
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .meta b {
    color: var(--ink);
  }

  .hold {
    display: grid;
    gap: 18px;
    min-width: 0;
  }

  section {
    display: grid;
    gap: 6px;
    min-width: 0;
  }

  h3 {
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
  }

  .kv {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(200px, 100%), 1fr));
    gap: 8px 20px;
    margin: 0;
  }

  .kv div {
    display: grid;
    gap: 1px;
  }

  dt,
  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  dd {
    margin: 0;
    font-size: var(--fs-14);
    color: var(--ink);
  }

  .lines {
    display: grid;
    gap: 3px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-13);
  }

  .lines li,
  .line {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 8px;
    align-items: baseline;
    font-size: var(--fs-13);
    color: var(--ink);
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
    font-size: var(--fs-13);
  }

  .links a,
  .links button {
    min-height: 36px;
    color: var(--ink2);
    text-decoration: underline;
    text-underline-offset: 3px;
  }
</style>
