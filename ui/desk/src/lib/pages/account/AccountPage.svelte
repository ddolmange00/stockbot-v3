<script lang="ts">
  /**
   * 계좌 — plan/UI.md §5.5 · §16. [국장 · 미장] 토글(합산은 환율 생산자가 없어 계약 공백).
   * 위: Toss 실계좌 칸 — Rust 표면에 조회 모델이 없어 서버가 선언한 계약 공백 줄. 아래: "Shadow 가상 장부 — 브로커 계좌 아님 · 주문 없음"
   * 머리 아래 러너 장부(`ui.runtime_account.v1`) — 실계좌 숫자와 섞지 않는다. 자본은 시장별로만.
   */
  import { demandTopics, desk } from '../../data/client.svelte';
  import type { RuntimeTopicId } from '../../data/protocol';
  import type { BookRow, RuntimeMarket } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { tabPath } from '../../nav';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Term from '../../widgets/Term.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import RowDefects from '../brief/RowDefects.svelte';
  import PageFrame from '../PageFrame.svelte';
  import Section from '../auto/Section.svelte';
  import { MARKET_WORD, decimalDirection, decimalText, gapOf, moneyText, sourceLine } from '../auto/view';

  let { tab }: { tab: string } = $props();

  let market = $state<RuntimeMarket>('KR');
  const topicId = $derived<RuntimeTopicId>(market === 'KR' ? 'runtimeAccountKr' : 'runtimeAccountUs');
  $effect(() => demandTopics('account-page', [topicId]));
  const topic = $derived(market === 'KR' ? desk.runtimeAccountKr : desk.runtimeAccountUs);

  const GAP_LABEL: Record<string, string> = {
    broker_account: 'Toss 실계좌(평가 · 예수금 · 보유)',
    combined: '국장·미장 합산',
    growth_curve: '성장 곡선(입금 보정 NAV)',
    plan_compliance: '계획 준수',
    unrealized_pnl: '평가 손익',
  };

  function cell(row: BookRow, key: string): string {
    const v = row[key];
    if (v === null || v === undefined) return '—';
    return typeof v === 'string' || typeof v === 'number' ? String(v) : '—';
  }

  /** 러너 행의 시각 열(서버가 RFC3339 UTC 로 바꿔 보낸 `*_at`). */
  function atStamp(row: BookRow, key: string): string {
    const v = row[key];
    return typeof v === 'string' && !Number.isNaN(Date.parse(v)) ? kstStamp(v, now.minute) : '—';
  }

  function nameOf(row: BookRow): string {
    const name = row.name;
    const symbol = row.symbol;
    return typeof name === 'string' ? name : typeof symbol === 'string' ? symbol : cell(row, 'instrument_id');
  }
</script>

<PageFrame page="account" {tab} tabHref={(t) => tabPath('account', t)}>
  <div class="page">
    <div class="toggle" role="group" aria-label="시장">
      {#each ['KR', 'US'] as const as m (m)}
        <button type="button" class="chip" aria-pressed={market === m} onclick={() => (market = m)}>{MARKET_WORD[m]}</button>
      {/each}
      <button type="button" class="chip" aria-disabled="true" use:tip={'국장·미장 합산은 환율 생산자가 없어 싣지 않음'}>합산</button>
    </div>

    <TopicBody state={topic} topic={topicId}>
      {#snippet skeleton()}<SkLines lines={8} />{/snippet}
      {#snippet children(env)}
        {@const d = env.data}
        {@const src = sourceLine(d.runtime_source)}
        <p class="source tone-{src.tone}" use:tip={src.tip}>{MARKET_WORD[market]} 러너 원천 · {src.text}</p>

        <Section id="acct-broker" eyebrow="AC" title="브로커 실계좌">
          <div class="gaps">
            {#each d.gaps.filter((g) => g.field === 'broker_account' || g.field === 'combined' || (tab === 'holdings' && g.field === 'growth_curve') || (tab === 'plan' && g.field === 'plan_compliance')) as g (g.field)}
              <ContractGap field={GAP_LABEL[g.field] ?? g.field} reason={g.reason} compact />
            {/each}
          </div>
        </Section>

        <Section id="acct-shadow" eyebrow="SHADOW" title="Shadow 가상 장부 — 브로커 계좌 아님 · 주문 없음" meta={d.account ? { tone: 'muted', text: `계좌 ${d.account.account_id} · 개정 ${d.account.revision}` } : null}>
          {#if d.account}
            {@const a = d.account}
            <dl class="readout">
              <div><dt>시작 자본</dt><dd class="tnum">{moneyText(a.opening, a.currency)}</dd></div>
              <div><dt>현금</dt><dd class="tnum">{moneyText(a.cash, a.currency)}</dd></div>
              <div><dt>예약</dt><dd class="tnum">{moneyText(a.reserved, a.currency)}</dd></div>
              <div><dt>투입(원가)</dt><dd class="tnum">{moneyText(a.deployed, a.currency)}</dd></div>
              <div><dt>누적 실현 손익</dt><dd class="tnum dir-{decimalDirection(a.realized_pnl)}">{moneyText(a.realized_pnl, a.currency)}</dd></div>
              <div><dt>수수료(누적 · 보유분)</dt><dd class="tnum">{moneyText(a.accrued_fee, a.currency)} · {moneyText(a.open_fee_basis, a.currency)}</dd></div>
            </dl>
            {@const g = gapOf(d.gaps, 'unrealized_pnl')}
            {#if g}<ContractGap field="평가 손익" reason={g.reason} compact />{/if}
            {#if d.control}
              <p class="ctl">KILL <Term domain="killState" code={d.control.kill.engaged === true ? 'ENGAGED' : d.control.kill.engaged === false ? 'CLEAR' : null} empty="모름" /> · 신규 진입 {d.control.paused === true ? '정지' : d.control.paused === false ? '개방' : '모름'}{#if d.control.blank_reason} · {d.control.blank_reason}{/if}</p>
            {/if}
          {:else}
            <p class="blank">Shadow 계좌 없음 — {d.account_blank_reason ?? '사유 미제공'}</p>
          {/if}

          {#if tab === 'holdings'}
            <h3>보유 로트</h3>
            {#if d.lots === null}
              <p class="blank">{d.book_blank_reason ?? '사유 미제공'}</p>
            {:else if d.lots.length === 0}
              <p class="blank">보유 로트 없음</p>
            {:else}
              <div class="tbl-wrap">
                <table class="tbl">
                  <thead><tr><th>종목</th><th class="num">수량</th><th class="num">평단</th><th>전략</th><th>시나리오</th><th>진입</th></tr></thead>
                  <tbody>
                    {#each d.lots as l (l.position_id)}
                      <tr>
                        <td><span class="nm">{l.name ?? l.symbol ?? l.instrument_id}</span>{#if l.symbol}<span class="code mono">{l.symbol}</span>{/if}</td>
                        <td class="num tnum">{decimalText(l.qty)}</td>
                        <td class="num tnum">{decimalText(l.avg_price)}</td>
                        <td>{l.strategy} <span class="dim">{l.package_version}</span></td>
                        <td class="mono dim">{l.scenario_id} · {l.scenario_revision}</td>
                        <td class="tnum">{l.opened_at ? kstStamp(l.opened_at, now.minute) : '—'}</td>
                      </tr>
                    {/each}
                  </tbody>
                </table>
              </div>
            {/if}
            <h3>예약 · 대기 매수 · 러너가 믿는 주문</h3>
            {#if d.reservations === null}
              <p class="blank">{d.book_blank_reason ?? '사유 미제공'}</p>
            {:else}
              <ul class="rows">
                {#each d.reservations as r, i (i)}
                  <li>예약 <span class="mono">{cell(r, 'reservation_id')}</span> · <Term domain="reservation" code={cell(r, 'state')} /> · <Term domain="reservation" code={cell(r, 'reservation_class')} /> · {decimalText(cell(r, 'amount'))} {cell(r, 'currency')} · 만료 {atStamp(r, 'expires_at')}</li>
                {/each}
                {#each d.pending_buys ?? [] as r, i (i)}
                  <li>대기 매수 {nameOf(r)} · 수량 {decimalText(cell(r, 'qty'))} · <span class="mono">{cell(r, 'intent_id')}</span> · {atStamp(r, 'created_at')}</li>
                {/each}
                {#each d.open_orders ?? [] as r, i (i)}
                  <li>주문 {nameOf(r)} · <Term domain="side" code={cell(r, 'side')} /> {decimalText(cell(r, 'qty'))} · <Term domain="orderState" code={cell(r, 'state')} /> · <span class="mono">{cell(r, 'intent_id')}</span></li>
                {/each}
              </ul>
              {#if d.reservations.length === 0 && (d.pending_buys?.length ?? 0) === 0 && (d.open_orders?.length ?? 0) === 0}<p class="blank">진행 중인 예약·대기 매수·주문 없음</p>{/if}
            {/if}
          {:else if tab === 'fills'}
            <h3>체결</h3>
            {#if d.fills === null}
              <p class="blank">{d.execution_blank_reason ?? '사유 미제공'}</p>
            {:else if d.fills.length === 0}
              <p class="blank">체결 없음</p>
            {:else}
              <div class="tbl-wrap">
                <table class="tbl">
                  <thead><tr><th>시각</th><th>종목</th><th>구분</th><th class="num">수량</th><th class="num">가격</th><th class="num">수수료</th><th>귀속</th></tr></thead>
                  <tbody>
                    {#each d.fills as f (f.fill_id)}
                      <tr>
                        <td class="tnum">{f.occurred_at ? kstStamp(f.occurred_at, now.minute) : '—'}</td>
                        <td>{f.name ?? f.symbol ?? f.instrument_id}</td>
                        <td><Term domain="side" code={f.side} /></td>
                        <td class="num tnum">{decimalText(f.qty)}</td>
                        <td class="num tnum">{decimalText(f.price)}</td>
                        <td class="num tnum">{decimalText(f.fee)}</td>
                        <td><Term domain="attribution" code={f.attribution} /></td>
                      </tr>
                    {/each}
                  </tbody>
                </table>
              </div>
            {/if}
            <h3>주문(execd)</h3>
            {#if d.orders === null}
              <p class="blank">{d.execution_blank_reason ?? '사유 미제공'}</p>
            {:else}
              <ul class="rows">
                {#each d.orders as o, i (i)}
                  <li>{nameOf(o)} · <Term domain="side" code={cell(o, 'side')} /> {decimalText(cell(o, 'qty'))} (체결 {decimalText(cell(o, 'filled_qty'))}) · <Term domain="orderState" code={cell(o, 'state')} /> · <Term domain="execMode" code={cell(o, 'execution_mode')} /> · <span class="mono">{cell(o, 'order_id')}</span></li>
                {/each}
              </ul>
            {/if}
          {/if}
          <RowDefects defects={d.defects} />
        </Section>
      {/snippet}
    </TopicBody>
  </div>
</PageFrame>

<style>
  .page {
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

  .source {
    margin-bottom: 16px;
    font-size: var(--fs-14);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .source.tone-warn {
    color: var(--warn);
  }

  .gaps {
    display: grid;
    gap: 2px;
    margin-bottom: 24px;
  }

  .readout {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 28px;
    margin: 0 0 8px;
  }

  .readout div {
    display: grid;
    gap: 2px;
  }

  .readout dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .readout dd {
    margin: 0;
    font-size: var(--fs-16);
    color: var(--ink);
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  .ctl {
    margin-top: 8px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  h3 {
    margin: 20px 0 8px;
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
  }

  .blank,
  .dim {
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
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

  .nm {
    font-weight: 500;
  }

  .code {
    margin-left: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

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
</style>
