<script lang="ts">
  /**
   * 포트폴리오 › 계좌 상세(DESK-1101 §5-5 — 맨 위 띠에서 내린 칸들, PC 앵커 팝오버 · 폰 시트 같은 부품). 계좌 = 증권사 그대로(FIX-1025 E5,
   * 정민님 10-25): 계좌 주제의 `broker_book`(예수금 · 보유 종목 수 · 그날 매수 · 매도 금액 · 수수료 — 포트폴리오 답에 없는 칸)과 띠와 같은 포트폴리오
   * 답의 `capital` 칸(capCells — 보유 평가 · 투입 · 추매 예약 · 걸린 매수 · 신규 진입 가능 · 추매 부족) · 조회 시각 · 잠정 · 지금 값 아님 · 러너 원천.
   * 총평가 · 현금(주문가능) · 평가손익은 띠 한 곳(같은 이름 다른 값을 만들지 않는다). 화면은 더하거나 나누지 않고, 빈 칸은 0 이 아니라 사유 머리말.
   */
  import { NO_REASON, headClause, qualityText, reasonText } from '../../blank';
  import type { RuntimeAccountData, RuntimeMarket, RuntimePortfolioData } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import FactList, { type Fact } from '../../widgets/FactList.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Absent from '../../widgets/state/Absent.svelte';
  import { capCarried, capCells, capNum, capUnit } from './capital';
  import { MARKET_WORD, absentShort, sourceLine } from './view';

  let {
    market,
    acc,
    d,
    phone = false,
  }: {
    market: RuntimeMarket;
    /** 계좌 주제(증권사 잔고 원문) — 받는 중이면 null. */
    acc: RuntimeAccountData | null;
    /** 띠와 같은 포트폴리오 답(자금 칸). */
    d: RuntimePortfolioData;
    phone?: boolean;
  } = $props();

  const bk = $derived(acc?.broker_book ?? null);
  const src = $derived(acc ? sourceLine(acc.runtime_source) : null);

  /** 증권사 칸 하나 — 값이 없으면 사유 머리말(0 이 아니다). */
  function cell(label: string, v: string | null, currency: string, why: string | null | undefined, hint: string | null = null): Fact {
    if (v !== null) return { label, value: `${capNum(v, currency)}${capUnit(currency) === '원' ? '원' : ` ${capUnit(currency)}`}`, hint };
    const h = headClause(why ? reasonText(why) : NO_REASON);
    return { label, value: null, why: h.head, hint: h.tip ?? hint };
  }

  const facts = $derived.by((): Fact[] => {
    if (!bk || !bk.cash) return [];
    const c = bk.cash;
    const cur = bk.currency;
    const out: Fact[] = [
      cell('예수금', c.deposit, cur, c.why.deposit, '매수 대금은 결제(국장 D+2) 전까지 아직 빠지지 않음'),
      bk.holdings === null ? { label: '보유 종목', value: null, why: headClause(reasonText(bk.holdings_blank_reason)).head } : { label: '보유 종목', value: `${bk.holdings.length}종목` },
      cell('오늘 매수 금액', bk.day.buy_amount_today, cur, bk.day.why.buy_amount_today),
      cell('오늘 매도 금액', bk.day.sell_amount_today, cur, bk.day.why.sell_amount_today),
      cell('오늘 수수료', bk.day.fees_today, cur, bk.day.why.fees_today, '증권사 잔고의 그날 수수료 · 세금'),
    ];
    if (d.capital) {
      for (const x of capCells(d.capital, phone, d.pnl, d.pnl_blank_reason)) {
        out.push(x.value !== null ? { label: x.label, value: `${x.value}${x.unit === '원' ? x.unit : ` ${x.unit}`}${x.extra ? ` · ${x.extra}` : ''}` } : { label: x.label, value: null, why: x.why ?? NO_REASON });
      }
    } else {
      out.push({ label: '자금', value: null, why: headClause(reasonText(d.capital_blank_reason)).head, hint: d.capital_blank_reason });
    }
    return out;
  });

  const stamp = $derived.by(() => {
    if (!bk?.cash) return null;
    const c = bk.cash;
    const at = c.total_eval_as_of ?? c.as_of;
    return [
      `증권사 잔고${at ? ` ${kstStamp(at, now.minute)} 조회` : ''}`,
      c.total_eval_provisional_reason ? '총평가 정산 전 잠정' : null,
      !c.usable_now ? `지금 값이 아님 — ${headClause(c.blank_reason ? reasonText(c.blank_reason) : qualityText(c.quality)).head}` : null,
    ]
      .filter(Boolean)
      .join(' · ');
  });
  const carried = $derived(d.capital ? capCarried(d.capital) : null);
</script>

<div class="acct" class:phone>
  {#if bk && bk.cash}
    {#if phone}
      <FactList {facts} label="{MARKET_WORD[market]} 증권사 계좌" />
    {:else}
      <dl class="facts">
        {#each facts as f (f.label)}
          <div use:tip={f.hint ?? null}><dt>{f.label}</dt>{#if f.value !== null}<dd class="tnum" class:up={f.tone === 'up'} class:down={f.tone === 'down'}>{f.value}</dd>{:else}<dd class="why">{f.why}</dd>{/if}</div>
        {/each}
      </dl>
    {/if}
    {#if carried}<p class="note">{carried}</p>{/if}
    {#if bk.cash.total_eval_basis}<p class="note" use:tip={bk.cash.total_eval_basis}>총평가금액 = {bk.cash.total_eval_basis.split(' — ')[0]}</p>{/if}
    {#if stamp}<p class="note tnum" use:tip={bk.cash.total_eval_provisional_reason ?? (bk.cash.blank_reason ? reasonText(bk.cash.blank_reason) : null)}>{stamp}</p>{/if}
    {#if src && src.tone !== 'ok'}<p class="note" use:tip={src.tip}>러너 원천 — {headClause(src.text).head}</p>{/if}
  {:else if acc === null}
    <SkLines lines={4} />
  {:else}
    <Absent what="증권사 계좌" reason={[bk ? bk.cash_blank_reason : acc.broker_book_blank_reason, src ? `원천 ${src.text}` : null].filter(Boolean).join(' · ')} short={absentShort(acc.runtime_source) ?? (phone ? '증권사 계좌 값 없음' : null)} />
  {/if}
</div>

<style>
  .acct {
    display: grid;
    gap: 6px;
    min-width: 0;
  }

  .facts {
    margin: 0;
  }

  .facts div {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 16px;
    padding: 6px 0;
    border-top: 1px solid var(--line);
  }

  .facts div:first-child {
    border-top: 0;
  }

  dt {
    flex: none;
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  dd {
    margin: 0;
    min-width: 0;
    font: var(--fs-14) var(--f-mono);
    color: var(--ink);
    text-align: right;
    overflow-wrap: anywhere;
  }

  dd.why {
    font: var(--fs-13) var(--f-sans);
    color: var(--ink3);
  }

  dd.up {
    color: var(--up);
  }

  dd.down {
    color: var(--down);
  }

  .note {
    margin: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .acct.phone .note {
    font-size: var(--fs-13);
  }
</style>
