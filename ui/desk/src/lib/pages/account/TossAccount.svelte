<script lang="ts">
  /**
   * 계좌 — Toss 실계좌(읽기 전용) — plan/UI.md §5.5 AC1–AC5 · §20 `ui.account.v1`.
   * 받는 법: 페이지가 열려 있는 동안 `account` 주제를 요구하고, 스냅샷·주문 원장이 바뀌면 서버가 WS invalidate 를 보낸다(주기 조회 없음 —
   * 옛 5초 전체 폴링 폐지). 시장은 따로 본다(국장 = 원화 계좌 · 미장 = USD 계좌). 합산은 토스 원화 개요와 자본 스냅샷의 환산값뿐이고
   * "표시용"으로 적는다. 값·판정은 만들지 않는다: 손익·비중·실현은 서버(토스·FIFO 원장 규칙) 값, 화면은 자릿수·백분율 표기만.
   */
  import { NO_REASON, reasonText } from '../../blank';
  import { demandTopics, desk } from '../../data/client.svelte';
  import type { AccountData, Holding, PeriodKey } from '../../data/stage6';
  import { say } from '../../glossary';
  import { PERIODS } from '../../data/stage6';
  import { ago, kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Mark from '../../widgets/state/Mark.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Term from '../../widgets/Term.svelte';
  import RowDefects from '../brief/RowDefects.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import AccountCurve from './AccountCurve.svelte';
  import AcctSection from './AcctSection.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import type { Tone } from '../auto/view';
  import {
    CAPITAL_V1,
    PERIOD_WORD,
    VIEW_WORD,
    amountText,
    decimalDirection,
    fillsOf,
    fracPct,
    holdingsOf,
    isCapitalV1,
    plainText,
    signedAmount,
    type AccountView,
  } from './view';

  let { tab, view }: { tab: string; view: AccountView } = $props();

  $effect(() => demandTopics('account-toss', ['account']));
  const topic = $derived(desk.account);

  let period = $state<PeriodKey | 'all'>('all');
  const PERIOD_OPTIONS = (['all', ...PERIODS] as const).map((p) => ({ id: p, label: PERIOD_WORD[p] }));

  const GAP_LABEL: Record<string, string> = {
    live_quote: '보유 종목 실시간 시세',
    plan_review: '계획 준수 복기',
    advice: '보유 조언 · 손절·목표 지정',
    combined_realized: '국장·미장 실현 손익 합산',
  };

  const STATUS_TONE: Record<string, Tone> = { LIVE: 'ok', STALE: 'warn', NOT_WIRED: 'muted', BROKEN: 'crit' };

  function openSymbol(event: MouseEvent, market: string, code: string): void {
    if (market !== 'KR' && market !== 'US') return;
    overlays.open('drawer', { type: 'symbol', market, code }, { returnFocus: event.currentTarget as HTMLElement });
  }

  function gapsFor(d: AccountData, fields: readonly string[]) {
    return d.gaps.filter((g) => fields.includes(g.field));
  }

  type LeadPart = { text: string; cls: string };

  /**
   * 요약 한 줄(합계 판독줄과 겹치지 않는 사실만 — 한 사실 한 곳): 시장 보유 수 · 오늘 기여 1위(서버 보유 행의 오늘 손익) · 손실 종목 수.
   * 화면은 서버 값의 크기 비교·개수만 하고 새 판정을 만들지 않는다. 합산은 통화가 섞여 기여 비교를 하지 않는다.
   */
  function leadLine(d: AccountData, v: AccountView): LeadPart[] | null {
    const rows = holdingsOf(d, v);
    if (rows === null) return null;
    const parts: LeadPart[] = [{ text: `${VIEW_WORD[v]} 보유 ${rows.length}`, cls: '' }];
    if (v !== 'ALL') {
      const top = rows
        .map((h) => ({ h, n: Number(h.daily_pnl) }))
        .filter((x) => Number.isFinite(x.n) && x.n !== 0)
        .sort((x, y) => y.n - x.n)[0];
      if (top) parts.push({ text: `오늘 기여 1위 ${top.h.name} ${signedAmount(top.h.daily_pnl, top.h.currency)}`, cls: `dir-${decimalDirection(top.h.daily_pnl)}` });
    }
    if (rows.length) parts.push({ text: `손실 ${rows.filter((h) => decimalDirection(h.pnl) === 'down').length}종목`, cls: '' });
    return parts;
  }

  /** 비중 막대 폭 — 서버 비중(분수)을 그대로 %로(최대 100). */
  function weightBar(w: string | null): string {
    const n = w === null ? NaN : Number(w);
    return Number.isFinite(n) ? `${Math.max(0, Math.min(100, n * 100)).toFixed(1)}%` : '0%';
  }

  function rateTip(h: Holding): string {
    return `평가손익률 원값 ${h.pnl_rate} · 비용 뒤 ${fracPct(h.pnl_rate_after_cost)} · 오늘 ${fracPct(h.daily_rate)}`;
  }
</script>

<TopicBody state={topic} topic="account">
  {#snippet skeleton()}<SkLines lines={10} />{/snippet}
  {#snippet children(env)}
    {@const d = env.data}
    {@const b = d.broker}
    {@const lead = leadLine(d, view)}
    <div class="toss">
      <!-- 첫 줄 = 이 화면의 결론(TERDIEN 시안 BRIEF §1-5) — 서버 합계·보유 행만 잇는다(새 판정 없음). -->
      {#if lead}<p class="ds-lead">{#each lead as part, i (i)}{#if i > 0}<span class="sep" aria-hidden="true">{' · '}</span>{/if}<span class={part.cls}>{part.text}</span>{/each}</p>{/if}
      <!-- AC1 판독줄 — 동기화 상태가 맨 위(요약 먼저). -->
      <AcctSection
        id="acct-readout"
        title="토스증권 · 읽기 전용"
        rule={false}
        meta={{ tone: STATUS_TONE[b.status] ?? 'muted', text: `동기화 · ${b.observed_at ? `${kstStamp(b.observed_at, now.ms)} (${ago(b.observed_at, now.ms)})` : '관측 없음'}`, tip: b.snapshot_id ? `스냅샷 ${b.snapshot_id} · 신선 기준 ${b.stale_after_sec}초` : null }}
      >
        <p class="sync">
          <span use:tip={b.account_ref ? `계좌 ${b.account_ref}` : null}>동기화 <Term domain="status" code={b.status} /></span>{#if b.blank_reason} <Mark tone={b.status === 'BROKEN' ? 'crit' : 'warn'} label="토스 동기화" reason={b.blank_reason} />{/if}
          {#if b.position_count !== null} · 보유 {b.position_count}종목(전 시장){/if}
        </p>

        {#if view === 'ALL'}
          {@const t = d.combined.broker_totals}
          {@const c = d.combined.capital}
          <dl class="readout">
            <div><dt>토스 원화 개요 · 평가 <Mark tone="muted" label="원화 합계" reason="표시용 — 두 계좌는 따로 굴러가며 이 숫자로 판단하지 않는다(환산은 토스 · 자본 스냅샷이 한 값 그대로)" /></dt><dd class="tnum">{amountText(t.market_krw, 'KRW')}{#if t.blank_reason} <Mark label="토스 원화 개요" reason={t.blank_reason} />{/if}</dd></div>
            <div><dt>평가손익</dt><dd class="tnum dir-{decimalDirection(t.pnl_krw)}" use:tip={t.pnl_rate ? `원값 ${t.pnl_rate}` : null}>{signedAmount(t.pnl_krw, 'KRW')} · {fracPct(t.pnl_rate)}</dd></div>
            <div><dt>오늘 손익</dt><dd class="tnum dir-{decimalDirection(t.daily_pnl_krw)}">{signedAmount(t.daily_pnl_krw, 'KRW')} · {fracPct(t.daily_pnl_rate)}</dd></div>
            <div>
              <dt>원화 환산 NAV{#if c?.kst_date} <span class="dim tnum">{c.kst_date.slice(5).replace('-', '.')}</span>{/if}</dt>
              <dd class="tnum">
                {#if c && c.nav_krw !== null}{amountText(c.nav_krw, 'KRW')}{:else}<span class="dim">—</span> <Mark tone="muted" text={c ? say('capital', c.status, '값 없음') : '스냅샷 없음'} label="원화 환산 NAV" reason={c ? (c.blank_reason ?? (c.status ? say('capital', c.status) : NO_REASON)) : (d.combined.capital_blank_reason ?? '자본 스냅샷 없음')} />{/if}
                {#if c && isCapitalV1(c.schema_version)} <Mark tone="muted" text={say('capitalSchema', CAPITAL_V1)} label="원화 환산 NAV 판본" reason="capital_snapshot.v1 — 토스 원화 개요의 보유평가(국장 보유만)로 계산해 미장 보유가 빠져 있다" />{/if}
              </dd>
            </div>
            <div>
              <dt>USD/KRW</dt>
              <dd class="tnum">{c?.fx.rate ? plainText(c.fx.rate) : '—'}{#if c?.fx.status && c.fx.status !== 'OK'} <Mark label="환율" reason={`${say('capital', c.fx.status)}${c.fx.as_of ? ` · 기준 ${kstStamp(c.fx.as_of, now.ms)}` : ''} — ${c.fx.status === 'MARKET_CLOSED_CLOSE' ? '외환 휴장 동안 마지막 마감 환율로 원화 환산함' : '6시간을 넘긴 환율로는 원화 환산하지 않음'}`} />{/if}</dd>
            </div>
          </dl>
          {#each gapsFor(d, ['combined_realized']) as g (g.field)}<ContractGap field={GAP_LABEL[g.field] ?? g.field} reason={g.reason} compact />{/each}
        {:else}
          {@const m = d.markets[view]}
          {@const t = m.totals}
          <dl class="readout">
            <div><dt>{VIEW_WORD[view]} 계좌 NAV</dt><dd class="tnum">{t ? amountText(t.nav, m.currency, t.nav_blank_reason ? '—' : NO_REASON) : '—'}</dd></div>
            <div><dt>예수금</dt><dd class="tnum">{amountText(m.cash.amount, m.currency, m.cash.blank_reason ? '—' : NO_REASON)}</dd></div>
            <div><dt>보유 평가</dt><dd class="tnum">{t ? amountText(t.market_value, m.currency) : '—'}</dd></div>
            <div><dt>평가손익</dt><dd class="tnum dir-{decimalDirection(t?.pnl ?? null)}">{t ? `${signedAmount(t.pnl, m.currency)} · ${fracPct(t.pnl_rate)}` : '—'}</dd></div>
            <div><dt>오늘 손익</dt><dd class="tnum dir-{decimalDirection(t?.daily_pnl ?? null)}">{t ? signedAmount(t.daily_pnl, m.currency) : '—'}</dd></div>
          </dl>
          {#if m.cash.blank_reason || t?.nav_blank_reason || t?.excluded_reason || m.totals_blank_reason}
            <p class="marks">
              {#if m.cash.blank_reason}<Mark text="예수금" label="예수금" reason={m.cash.blank_reason} />{/if}
              {#if t?.nav_blank_reason}<Mark text="NAV" label="계좌 NAV" reason={t.nav_blank_reason} />{/if}
              {#if t?.excluded_reason}<Mark tone="muted" text="제외 보유" label="합계에서 뺀 보유" reason={t.excluded_reason} />{/if}
              {#if m.totals_blank_reason}<Mark text="합계" label="합계" reason={m.totals_blank_reason} />{/if}
            </p>
          {/if}
          <dl class="readout realized">
            {#each PERIODS as p (p)}
              {@const w = m.realized.periods?.[p] ?? null}
              <div>
                <dt>{PERIOD_WORD[p]} 실현</dt>
                <dd class="tnum dir-{decimalDirection(w?.amount ?? null)}" use:tip={w ? `${w.start} ~ ${w.through} · 체결 ${w.fill_count} · 실현 ${w.realized_count}${w.unmatched_sells ? ` · 맞는 매수 없는 매도 ${w.unmatched_sells}` : ''}` : null}>
                  {w ? signedAmount(w.amount, m.currency, reasonText(w.blank_reason)) : '—'}
                </dd>
              </div>
            {/each}
          </dl>
          <p class="marks">
            <Mark tone="muted" text="실현 기준" label="실현 손익" reason={`토스 주문 원장 선입선출(수수료·세금 뺀 값) · 기간은 ${view === 'KR' ? '한국' : '뉴욕'} 날짜 기준${m.realized.today ? ` · 오늘 ${m.realized.today}` : ''}${m.realized.unstamped ? ` · 시각 없는 체결 ${m.realized.unstamped}건 제외` : ''}`} />
            {#if m.realized.blank_reason}<Mark text="실현" label="실현 손익" reason={m.realized.blank_reason} />{/if}
          </p>
        {/if}
      </AcctSection>

      {#if tab === 'holdings'}
        {@const rows = holdingsOf(d, view)}
        <AcctSection id="acct-curve" title="성장 곡선" meta={{ tone: 'muted', text: view === 'ALL' ? '원화 환산 · 표시용' : `${VIEW_WORD[view]} 계좌 · ${view === 'KR' ? '원' : 'USD'}` }}>
          <AccountCurve curve={d.curve} {view} gapReason={d.gaps.find((g) => g.field === 'per_market_curve')?.reason ?? null} />
        </AcctSection>

        <AcctSection id="acct-holdings" title="보유·현금" meta={{ tone: 'muted', text: '현재가 = 토스 관측 시각 값' }}>
          {#if rows === null}
            <p class="blank">{view === 'ALL' ? d.markets.KR.holdings_blank_reason : d.markets[view].holdings_blank_reason}</p>
          {:else if rows.length === 0}
            <p class="blank">{view === 'ALL' ? '보유 0건' : (d.markets[view].holdings_blank_reason ?? '보유 0건')}</p>
          {:else}
            <div class="tbl-wrap">
              <table class="tbl">
                <thead>
                  <tr><th>이름</th><th class="num">수량</th><th class="num">평단</th><th class="num">현재가</th><th class="num">평가금액</th><th class="num">평가손익</th><th class="num">수익률</th><th class="num">오늘</th><th class="wcol">비중</th></tr>
                </thead>
                <tbody>
                  {#each rows as h (h.position_id)}
                    <tr>
                      <td>
                        <button type="button" class="nm" onclick={(e) => openSymbol(e, h.market, h.symbol)}>{h.name}</button>
                        <span class="code mono">{h.symbol}</span>{#if view === 'ALL'}<span class="dim"> · {h.market} · {h.currency}</span>{/if}
                      </td>
                      <td class="num tnum">{plainText(h.quantity)}</td>
                      <td class="num tnum">{plainText(h.avg_price)}</td>
                      <td class="num tnum">{plainText(h.last_price)}</td>
                      <td class="num tnum">{amountText(h.market_value, h.currency)}</td>
                      <td class="num tnum dir-{decimalDirection(h.pnl)}" use:tip={rateTip(h)}>{signedAmount(h.pnl, h.currency)}</td>
                      <td class="num tnum dir-{decimalDirection(h.pnl)}">{fracPct(h.pnl_rate)}</td>
                      <td class="num tnum dir-{decimalDirection(h.daily_pnl)}" use:tip={`오늘 ${fracPct(h.daily_rate)}`}>{signedAmount(h.daily_pnl, h.currency)}</td>
                      <td class="wcol" use:tip={h.weight_blank_reason}>
                        <span class="wbar"><span class="track" aria-hidden="true"><i style:width={weightBar(h.weight)}></i></span><span class="tnum wv">{h.weight !== null ? fracPct(h.weight).replace(/^\+/, '') : '—'}</span></span>
                      </td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
            <p class="dim">비중 = 그 시장 계좌 NAV(그 통화 예수금 + 보유 평가) 대비</p>
          {/if}
          <ContractGap field="계좌 현금 상세(주문 가능 · D+1 · D+2 · 미수 · 이자)" reason="ui.account.v1 cash 는 예수금 한 값뿐 — 결제 예정·주문 가능 계약 필요" />
          {#each gapsFor(d, ['live_quote']) as g (g.field)}<ContractGap field={GAP_LABEL[g.field] ?? g.field} reason={g.reason} compact />{/each}
        </AcctSection>


        {#if view === 'ALL' && d.other_holdings.length}
          <p class="dim">국장·미장 밖 보유 {d.other_holdings.length}건은 합산 표에만 보인다.</p>
        {/if}
      {:else if tab === 'fills'}
        {@const rows = fillsOf(d, view, period)}
        <AcctSection id="acct-fills" title="체결" meta={{ tone: 'muted', text: `${rows.length}건 · 원장 전체 ${d.fills_total_count}건` }}>
          <div class="chips">
            <Segmented label="기간" options={PERIOD_OPTIONS} value={period} onchange={(p) => (period = p)} />
          </div>
          {#if d.fills_blank_reason}
            <p class="blank">{d.fills_blank_reason}</p>
          {:else if rows.length === 0}
            <p class="blank">{PERIOD_WORD[period]} 체결 없음</p>
          {:else}
            <div class="tbl-wrap">
              <table class="tbl">
                <thead>
                  <tr><th>시각</th><th>종목</th><th>구분</th><th class="num">수량</th><th class="num">가격</th><th class="num">수수료·세금</th><th class="num">실현</th></tr>
                </thead>
                <tbody>
                  {#each rows as f (f.order_id)}
                    <tr>
                      <td class="tnum">{f.filled_at ? kstStamp(f.filled_at, now.minute) : '—'}{#if f.local_date}<span class="sub">{f.local_date}</span>{/if}</td>
                      <td>
                        {#if f.market}<button type="button" class="nm" onclick={(e) => openSymbol(e, f.market ?? '', f.symbol)}>{f.name ?? f.symbol}</button>{:else}<span class="nm">{f.name ?? f.symbol}</span>{/if}
                        <span class="code mono">{f.symbol}</span>
                        {#if !f.market}<span class="reason">{f.name_blank_reason ?? `시장 값 없음 — ${NO_REASON}`}</span>{/if}
                      </td>
                      <td><Term domain="side" code={f.side} /> <span class="dim"><Term domain="tossOrder" code={f.status} /></span></td>
                      <td class="num tnum">{plainText(f.quantity)}</td>
                      <td class="num tnum">{plainText(f.price)}</td>
                      <td class="num tnum">{amountText(f.commission, f.currency)} · {amountText(f.tax, f.currency)}</td>
                      <td class="num tnum dir-{decimalDirection(f.realized_pnl)}" use:tip={f.realized_pnl ? `원값 ${f.realized_pnl}` : null}>
                        {f.realized_pnl !== null ? signedAmount(f.realized_pnl, f.currency) : ''}<span class="sub"><Term domain="realized" code={f.realized_status} /></span>
                      </td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
            {#if d.fills_truncated}<p class="dim">최근 {d.fills.length}건만 — 원장 전체 {d.fills_total_count}건</p>{/if}
          {/if}
        </AcctSection>
      {:else if tab === 'plan'}
        {@const reviews = d.plan.entry_reviews.filter((r) => view === 'ALL' || r.market === view)}
        <AcctSection id="acct-plan" title="계획 준수 — 진입 때 얼린 검토" meta={{ tone: 'muted', text: `${reviews.length}건` }}>
          {#if d.plan.blank_reason}<p class="blank">{d.plan.blank_reason}</p>{/if}
          {#if reviews.length === 0 && !d.plan.blank_reason}<p class="blank">이 시장의 진입 검토 기록 없음</p>{/if}
          {#if reviews.length}
            <div class="tbl-wrap">
              <table class="tbl">
                <thead>
                  <tr><th>이름</th><th>처음 본 시각</th><th class="num">진입 수량</th><th class="num">평단</th><th class="num">추가 매수</th><th>진입 방식</th><th class="num">얼린 매수 점수</th><th class="num">종목 점수</th></tr>
                </thead>
                <tbody>
                  {#each reviews as r, i (r.position_id ?? i)}
                    <tr>
                      <td><span class="nm">{r.name ?? r.symbol ?? '—'}</span><span class="code mono">{r.symbol ?? ''}</span></td>
                      <td class="tnum">{r.first_seen_at ? kstStamp(r.first_seen_at, now.minute) : '—'}</td>
                      <td class="num tnum">{plainText(r.entry_qty)}</td>
                      <td class="num tnum">{plainText(r.entry_avg)}</td>
                      <td class="num tnum">{r.scale_in_count ?? '—'}</td>
                      <td>{r.entry_style ?? '—'}</td>
                      <td class="num tnum" use:tip={[r.buy_score_status, r.buy_score_frozen_at ? kstStamp(r.buy_score_frozen_at, now.minute) : null].filter(Boolean).join(' · ') || null}>{r.buy_score ?? '—'}{#if r.buy_score_grade}<span class="sub">{r.buy_score_grade}</span>{/if}</td>
                      <td class="num tnum">{r.stock_score ?? '—'}{#if r.stock_score_grade}<span class="sub">{r.stock_score_grade}</span>{/if}</td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
          {/if}
          <!-- TERDIEN 시안 계획 준수 표(셋업 · E 계획 대 실제 · 손절 계획 대 실제 · 청산 · 결과 · 지킴 판정 · 사유)는 계약에 없다. -->
          <ContractGap field="계획 준수 표(셋업 · E 계획/실제 · 손절 계획/실제 · 청산 · 결과 · 지킴 판정 · 사유)" reason="ui.account.v1 plan 은 진입 때 얼린 검토(수량·평단·점수)만 — 계획 대 실제 비교 계약 필요" />
          {#each gapsFor(d, ['plan_review', 'advice']) as g (g.field)}<ContractGap field={GAP_LABEL[g.field] ?? g.field} reason={g.reason} compact />{/each}
        </AcctSection>
      {/if}

      {#if d.row_defects.length}
        <details class="defects">
          <summary>원장 결함 파일 {d.row_defects.length}건 제외</summary>
          <ul>{#each d.row_defects as r (r.table + r.key)}<li class="mono">{r.table} · {r.key} — {r.reason}</li>{/each}</ul>
        </details>
      {/if}
      <RowDefects defects={d.defects} />
    </div>
  {/snippet}
</TopicBody>

<style>
  .toss {
    display: grid;
    gap: 0;
    min-width: 0;
  }

  .ds-lead {
    margin: 0 0 4px;
  }

  .sep {
    color: var(--ink3);
  }

  .sync {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .note {
    margin: 8px 0;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  /* 합계 판독줄(시안 .kv 6칸) — 위아래 가는 줄 사이 한 줄, 값 17px 고정폭. */
  .readout {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(140px, 1fr));
    gap: 8px 24px;
    margin: 10px 0 0;
    padding: 12px 0 14px;
    border-top: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
  }

  .readout div {
    display: grid;
    gap: 2px;
    min-width: 0;
  }

  .readout dt {
    display: flex;
    align-items: center;
    gap: 4px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .readout dd {
    margin: 0;
    font: 600 17px / 1.3 var(--f-mono);
    font-variant-numeric: tabular-nums;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .readout.realized {
    margin-top: 0;
    border-top: 0;
    padding-top: 10px;
  }

  .realized dd {
    font: 500 var(--fs-13) / 1.3 var(--f-mono);
  }

  .readout dd.dir-up,
  .dir-up {
    color: var(--up);
  }

  .readout dd.dir-down,
  .dir-down {
    color: var(--down);
  }

  .reason {
    display: block;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .blank,
  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .tbl-wrap {
    overflow-x: auto;
  }

  /* 시안 .tb — 머리 12px 흐림 · 줄 13px · 위아래 6px · 올리면 면 --s2. */
  .tbl {
    width: 100%;
    border-collapse: collapse;
    font-size: 13px;
  }

  .tbl th {
    padding: 0 12px 5px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    text-align: left;
    white-space: nowrap;
  }

  .tbl td {
    padding: 6px 12px 6px 0;
    border-bottom: 1px solid var(--line);
    vertical-align: top;
    white-space: nowrap;
  }

  .tbl th:last-child,
  .tbl td:last-child {
    padding-right: 0;
  }

  .tbl tbody tr:hover td {
    background: var(--s2);
  }

  .tbl .num {
    text-align: right;
    font-family: var(--f-mono);
  }

  .tbl td.wcol {
    width: 150px;
    vertical-align: middle;
  }

  .wbar {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .track {
    flex: 1;
    height: 6px;
    border-radius: 1px;
    background: var(--s3);
    overflow: hidden;
  }

  .track i {
    display: block;
    height: 100%;
    background: var(--ink2);
  }

  .wv {
    width: 44px;
    font: 400 12px / 1 var(--f-mono);
    text-align: right;
  }

  .nm {
    font: inherit;
    font-weight: 500;
    color: var(--ink);
    background: none;
    border: 0;
    padding: 0;
    cursor: pointer;
    text-align: left;
  }

  button.nm:hover {
    color: var(--pt);
  }

  .code {
    margin-left: 6px;
    font-size: 11px;
    color: var(--ink3);
  }

  .sub {
    display: block;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  /* 표 안 보조 글자는 같은 줄 — 한 행 한 줄(시안 밀도). */
  .tbl .sub {
    display: inline;
    margin-left: 6px;
    font-size: 11px;
  }

  .rows {
    display: grid;
    gap: 0;
    padding: 0;
    margin: 0;
    list-style: none;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .rows li {
    display: grid;
    gap: 2px;
    padding: 8px 0;
    border-bottom: 1px solid var(--line);
  }

  .chips {
    margin-bottom: 10px;
  }

  .marks {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 12px;
    margin: 4px 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .defects {
    font-size: var(--fs-12);
    color: var(--ink);
  }

  @media (max-width: 760px) {
    .readout {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
  }
</style>
