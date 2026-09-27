<script lang="ts">
  /**
   * G 보유 — 세션 요약 옆(2026-09-27 대표님 "봇 칸 빼고 … 보유 종목과 보유 포지션 손익 금액": 국장 탭 = 국장, 미장 탭 = 미장,
   * 통합 = 국장 · 미장 · 전체). 봇 상태는 상단 바(모드 배지·경보)와 자동매매가 정본이라 여기서 되풀이하지 않는다.
   * 원천 = 러너 `ui.runtime_auto.v1`(Shadow 장부 — 브로커 계좌 아님). 값은 holdings.ts 가 옮긴 서버 값 그대로: 평가 손익이
   * 없으면 0 이 아니라 빈 원 표지 + 사유(러너 `valuation.blank_reason`), 보유 0 건은 "보유 없음". 전체는 표시용 환산(원/달러 = 지수 테이프).
   * 종목 → P-01, 칸 머리 "포트폴리오 →".
   */
  import { desk } from '../../../data/client.svelte';
  import type { IndexItem } from '../../../data/contracts';
  import { currentError, describeError } from '../../../data/protocol';
  import { kstStamp, level } from '../../../format';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import Mark from '../../../widgets/state/Mark.svelte';
  import Skeleton from '../../../widgets/state/Skeleton.svelte';
  import { decimalDirection, decimalText, moneyText } from '../../auto/view';
  import { ZONES, zoneMeta, type ZoneId } from '../board';
  import { combinedPnl, marketHoldings, type HoldMarket, type MarketHoldings } from '../holdings';
  import type { ZoneLine } from '../view';
  import Zone from '../Zone.svelte';

  let { market }: { market: BriefMarket } = $props();

  const ID: ZoneId = 'G';
  const NAME: Record<HoldMarket, string> = { KR: '국장', US: '미장' };
  const markets = $derived<HoldMarket[]>(market === 'all' ? ['KR', 'US'] : [market]);
  const topicOf = (m: HoldMarket) => (m === 'KR' ? desk.runtimeAutoKr : desk.runtimeAutoUs);
  const views = $derived<Record<HoldMarket, MarketHoldings | null>>({
    KR: marketHoldings('KR', desk.runtimeAutoKr.env),
    US: marketHoldings('US', desk.runtimeAutoUs.env),
  });
  const fx = $derived<IndexItem | null>(desk.indexStrip.env?.data.items.find((it) => it.key === 'USDKRW') ?? null);
  const total = $derived(combinedPnl(views.KR, views.US, fx));

  const meta = $derived.by((): ZoneLine | string => {
    const shown = markets.map((m) => views[m]);
    if (shown.every((v) => v === null)) return zoneMeta(ZONES[ID]);
    const notReady = markets.filter((m) => views[m] && !views[m]!.source.ready);
    const text = 'Shadow 장부 · 주문 없음';
    if (!notReady.length) return { tone: 'ok', text, tip: `${text} — 러너 원천` };
    const why = notReady.map((m) => `${NAME[m]}: ${views[m]!.source.reason}`).join(' · ');
    return { tone: 'warn', text, tip: `러너 원천 준비 안 됨 — ${why}` };
  });

  function openSymbol(m: HoldMarket, symbol: string | null) {
    if (symbol) overlays.open('drawer', { type: 'symbol', market: m, code: symbol });
  }

  const fxTip = $derived(
    fx && fx.value !== null
      ? `표시용 환산 — 원/달러 ${level(fx.value)}${fx.as_of ? ` · ${kstStamp(fx.as_of, now.ms)}` : ''}${fx.status === 'STALE' ? ' · 지연' : ''} (지수 테이프 값, 판단에 쓰지 않음)`
      : '표시용 환산 — 원/달러 값 없음',
  );
</script>

<Zone id={ID} title={ZONES[ID].title} {meta} action={{ href: '/auto/portfolio', label: '포트폴리오 →' }}>
  <div class="hold">
    {#each markets as m (m)}
      {@const v = views[m]}
      {@const err = currentError(topicOf(m))}
      <section class="mkt" aria-label="{NAME[m]} 보유">
        <header class="row-head">
          <span class="mn">{NAME[m]}</span>
          <span class="k">평가 손익</span>
          {#if v === null}
            {#if err}
              <Mark tone="warn" text="조회 실패" reason="{NAME[m]} 러너 원천 조회 실패 — {describeError(err)}" />
            {:else}
              <Skeleton width="96px" height="16px" />
            {/if}
          {:else if v.pnl.value !== null}
            {@const dir = decimalDirection(v.pnl.value)}
            <span class="pnl tnum {dir ?? ''}">{moneyText(v.pnl.value, v.currency)}</span>
          {:else if v.pnl.reason === '보유 없음'}
            <span class="none">보유 없음</span>
          {:else}
            <Mark tone="muted" text="없음" label="{NAME[m]} 평가 손익" reason={v.pnl.reason} />
          {/if}
        </header>
        {#if v !== null}
          {#if v.rows.value === null}
            <p class="none"><Mark tone="muted" text="보유 목록 없음" label="{NAME[m]} 보유 목록" reason={v.rows.reason} /></p>
          {:else if v.rows.value.length > 0}
            <ul class="list">
              {#each v.rows.value as h (h.position_id)}
                <li>
                  <button type="button" class="sym" disabled={!h.symbol} onclick={() => openSymbol(m, h.symbol)} use:tip={`${h.instrument_id} · 평단 ${decimalText(h.avg_price)}`}>
                    {h.name ?? h.symbol ?? h.instrument_id}
                  </button>
                  <span class="qty tnum">{decimalText(h.qty)}주</span>
                  {#if h.pnl !== null}
                    <span class="rp tnum {decimalDirection(h.pnl) ?? ''}">{moneyText(h.pnl, v.currency)}</span>
                  {/if}
                </li>
              {/each}
            </ul>
          {/if}
        {/if}
      </section>
    {/each}
    {#if market === 'all'}
      <section class="mkt total" aria-label="전체 평가 손익(표시용 환산)">
        <header class="row-head">
          <span class="mn">전체</span>
          <span class="k" use:tip={fxTip}>원 환산 · 표시용</span>
          {#if total.krw.value !== null}
            {@const dir = total.krw.value > 0 ? 'up' : total.krw.value < 0 ? 'down' : 'flat'}
            <span class="pnl tnum {dir}" class:dim={total.fxStale} use:tip={fxTip}>{moneyText(String(total.krw.value), 'KRW')}</span>
            {#if total.fxStale}<Mark tone="warn" reason="원/달러 환율이 지연된 값 — {fxTip}" />{/if}
          {:else if total.krw.reason === '보유 없음'}
            <span class="none">보유 없음</span>
          {:else}
            <Mark tone="muted" text="없음" label="전체 평가 손익" reason={total.krw.reason} />
          {/if}
        </header>
      </section>
    {/if}
  </div>
</Zone>

<style>
  .hold {
    display: grid;
    gap: 14px;
    min-width: 0;
  }

  .mkt + .mkt {
    padding-top: 12px;
    border-top: 1px solid var(--line);
  }

  .row-head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
    min-width: 0;
  }

  .mn {
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink);
  }

  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .pnl {
    margin-left: auto;
    font: 500 var(--fs-18) / 1.2 var(--f-mono);
    color: var(--ink);
  }

  .pnl.dim {
    opacity: 0.6;
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  .none {
    margin-left: auto;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  p.none {
    margin: 4px 0 0;
  }

  .list {
    display: grid;
    gap: 2px;
    margin-top: 6px;
  }

  .list li {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-width: 0;
    font-size: var(--fs-13);
  }

  .sym {
    min-width: 0;
    text-align: left;
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .sym:hover:not(:disabled) {
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .qty {
    flex: none;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .rp {
    margin-left: auto;
    flex: none;
    font-size: var(--fs-13);
  }
</style>
