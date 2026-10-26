<script lang="ts">
  /**
   * 오른쪽 패널(정민님 10-19 확정 시안 — 스크롤 따라오지 않음): 호가(5단, 펼치면 10단 — 차트와 같은 높이에서 함께 보이게, 정민님 10-19) →
   * 셋업 → 관리(보유 시). 좁은 화면(본문 아래로 쌓일 때)도 같은 순서.
   * 셋업 = 일봉 차트 겹침 `overlays.setups`(서버 순서 그대로) — 줄마다 이름 · 상태 · 형성 · E/X/H · 진입선까지 · 봇 칸(러너 연결).
   * 줄을 누르면 차트가 그 셋업 도형으로 바뀐다(`setupFocus`). 호가 = 수집기 값(`/ws/v1` live.quote), 관리 = `ui.runtime_instrument.v1` 보유 로트의 관리 칸.
   * 화면은 상태 · 판정 · 순위를 만들지 않는다 — 값과 말은 서버 · 용어집.
   * 폰(≤ 760px, 2026-10-26): 차트 아래 셋업 줄(`chart/SetupSheet` — 누르면 셋업 시트)이 보일 때는 같은 셋업 목록을 여기서 다시 그리지 않는다
   * (`setupBar`). 셋업 줄이 없을 때(일봉 아닌 봉 · 셋업 겹침 없음 — 판정 못 한 까닭 줄)는 그대로 둔다. 누르는 줄 · 단추는 44px.
   */
  import type { Bar, BotEnvelope } from '../../../data/instrument';
  import type { LiveMessage } from '../../../data/live';
  import type { SetupItem, SetupOverlay } from '../../../data/setups';
  import { overlays } from '../../../shell/overlay.svelte';
  import ManagementLines from '../ManagementLines.svelte';
  import OrderBookPanel from '../OrderBookPanel.svelte';
  import SetupList from './SetupList.svelte';
  import type { Snippet } from 'svelte';
  import type { FlowIntradayData } from '../../../data/flowIntraday';
  import { kstHm } from '../../../format';
  import { now } from '../../../now.svelte';
  import { priceText } from '../view';
  import { tip } from '../../../shell/tooltip.svelte';
  import { viewport } from '../../../shell/viewport.svelte';

  let {
    market,
    live = null,
    bot,
    setups = null,
    bars = [],
    selected = null,
    onpick,
    loaded = false,
    unfollowed = null,
    bookHref = null,
    flow = null,
    scenario,
    next,
    setupBar = false,
  }: {
    market: 'KR' | 'US';
    live?: LiveMessage | null;
    bot: BotEnvelope | null;
    /** 일봉 차트 겹침의 셋업 블록 — 일봉을 아직 못 받았거나 옛 서버면 null. */
    setups?: SetupOverlay | null;
    /** 그 일봉(뺀 봉의 날짜를 읽는다). */
    bars?: readonly Bar[];
    /** 차트에 그리는 셋업(`itemKey`). */
    selected?: string | null;
    onpick: (item: SetupItem) => void;
    /** 일봉을 받았는가(셋업 블록이 없을 때 받는 중인지 · 서버가 싣지 않는지 가른다). */
    loaded?: boolean;
    /** 보유 중인데 공시가 '자동 청산 없는 동결'로 분류됐으면 그 공시 한 줄(제목·접수일) — 없으면 null. */
    unfollowed?: { title: string; filed_on: string | null } | null;
    /** v2 — 호가·체결 탭 주소(1호가 옆 [10단 호가 →]). 주면 호가 칸이 1호가 + 스프레드로 줄어든다. */
    bookHref?: string | null;
    /** 장중 수급(`ui.instrument_flow_intraday.v1`) — 오늘 수급 칸. */
    flow?: FlowIntradayData | null;
    /** 시나리오 칸(러너 계획 요약 — 부모의 SummaryLines). */
    scenario?: Snippet;
    /** 다음 일정 칸(부모의 일정 블록). */
    next?: Snippet;
    /** 차트가 폰 셋업 줄을 그리는가(일봉 셋업 겹침이 있음) — 폰에서 그때만 이 목록을 뺀다. */
    setupBar?: boolean;
  } = $props();
  const phone = $derived(viewport.narrow);

  const b = $derived(bot?.data ?? null);
  const held = $derived((b?.positions ?? []).filter((p) => p.held !== false && Number(p.qty) > 0));
  const heldQty = $derived(held.reduce((n, p) => n + Number(p.qty), 0));
  const qty = new Intl.NumberFormat('ko-KR');
  /** 호가 단계(정민님 10-19 — 5단, 펼치면 10단). 서버가 준 단계보다 많이 펼치지 않는다. */
  let deep = $state(false);
  const levels = $derived(live?.quote?.levels.length ?? 0);
  const depth = $derived(deep ? 10 : 5);

  /** 1호가 스프레드 — 매도1 − 매수1(서버 두 값의 차) · 매수1 대비 %. 한쪽이 없으면 없음. */
  const spread = $derived.by(() => {
    const q = live?.quote;
    const a = Number(q?.levels[0]?.ask ?? q?.ask);
    const bd = Number(q?.levels[0]?.bid ?? q?.bid);
    if (!q || !Number.isFinite(a) || !Number.isFinite(bd) || a <= 0 || bd <= 0) return null;
    return { abs: a - bd, pct: ((a - bd) / bd) * 100 };
  });
  const sh = new Intl.NumberFormat('ko-KR', { signDisplay: 'exceptZero' });
  /** 오늘 수급 줄 — 서버 장중 집계(수량, 주) 그대로. 값이 없으면 서버 사유. */
  const flowRows = $derived.by(() => {
    if (!flow) return [];
    const s = flow.summary;
    const est = flow.investor.estimate.at(-1) ?? null;
    const why = (k: string) => s.reasons[k] ?? flow.investor.blank_reason ?? flow.investor.status_reason ?? '값 없음';
    const rows: { n: string; v: number | null; why: string | null; tip: string | null }[] = [
      { n: '외국계 창구', v: s.foreign_member_net_qty, why: s.foreign_member_net_qty === null ? why('foreign_member_net_qty') : null, tip: '외국계 증권사 회원사 순매수(수량)' },
    ];
    if (est) {
      rows.push({ n: '외인 가집계', v: est.foreign_net_qty, why: est.foreign_net_qty === null ? '이 회차에 값 없음' : null, tip: '거래소 장중 투자자 가집계(수량)' });
      rows.push({ n: '기관 가집계', v: est.institution_net_qty, why: est.institution_net_qty === null ? '이 회차에 값 없음' : null, tip: '거래소 장중 투자자 가집계(수량)' });
    }
    rows.push({ n: '프로그램', v: s.program_net_qty, why: s.program_net_qty === null ? why('program_net_qty') : null, tip: '프로그램 순매수(수량)' });
    return rows;
  });
  const flowMax = $derived(Math.max(1, ...flowRows.map((r) => Math.abs(r.v ?? 0))));

  function openPosition(e: Event, id: string) {
    overlays.open('drawer', { type: 'runtimePosition', id }, { returnFocus: e.currentTarget as HTMLElement });
  }
</script>

<div class="rail" aria-label="호가 · 셋업 · 관리">
  {#if unfollowed && held.length}
    <div class="blk alert" role="status">
      <h2>보유 동결 · 자동 청산 없음</h2>
      <p>{unfollowed.title}{#if unfollowed.filed_on} · {unfollowed.filed_on}{/if}</p>
    </div>
  {/if}

  {#if bookHref}
  <!-- v2(시안 V2StockChart): 1호가 + 스프레드, 10단은 호가·체결 탭. -->
  <section class="blk" aria-label="1호가">
    <div class="hd rule"><h2>1호가</h2><a class="lk" href={bookHref}>10단 호가 →</a></div>
    <OrderBookPanel {live} {market} depth={1} />
    {#if spread}<p class="kv tnum"><span class="k">스프레드</span><span>{priceText(String(spread.abs))}</span><span class="k">{spread.pct.toFixed(2)}%</span></p>{/if}
  </section>
  {:else}
  <section class="blk" aria-label="호가">
    <div class="hd rule">
      <h2>호가</h2>
      {#if levels > 1}<span class="meta tnum">{Math.min(depth, levels)}단</span>{/if}
      {#if levels > 5}
        <button type="button" class="deep" aria-expanded={deep} onclick={() => (deep = !deep)}>{deep ? '5단으로' : '10단 펼치기'}</button>
      {/if}
    </div>
    <OrderBookPanel {live} {market} {depth} />
  </section>
  {/if}

  {#if !(phone && setupBar)}
    <SetupList {market} {setups} {bars} {selected} {onpick} {loaded} />
  {/if}

  {#if scenario}
    <section class="blk" aria-label="시나리오">
      <div class="hd rule"><h2>시나리오</h2><span class="meta">러너 계획 · 진입 · 무효 · 손절</span></div>
      {@render scenario()}
    </section>
  {/if}

  <section class="blk" aria-label="관리">
    <div class="hd rule"><h2>관리</h2>{#if held.length}<span class="meta tnum">{qty.format(heldQty)}주</span>{/if}</div>
    {#if held.length}
      {#each held as p (p.position_id)}
        <ManagementLines lot={p} label={held.length > 1 ? `계좌 ${p.account_id} · 로트 ${p.lot_id}` : null} />
        <button type="button" class="more" onclick={(e) => openPosition(e, p.position_id)}>로트 자세히</button>
      {/each}
    {:else if b}
      <p class="none">보유 없음{b.closed_positions ? ` · 지난 보유 ${b.closed_positions}건` : ''}</p>
    {:else}
      <p class="dim">러너 사실 받는 중</p>
    {/if}
  </section>

  {#if bookHref}
    <section class="blk" aria-label="오늘 수급">
      <div class="hd rule"><h2>오늘 수급</h2>{#if flow?.investor.as_of}<span class="meta tnum">장중 {kstHm(flow.investor.as_of, now.ms)} · 수량(주)</span>{/if}</div>
      {#if !flow}
        <p class="dim">장중 수급 받는 중</p>
      {:else if flow.market === 'US'}
        <p class="none">미장 장중 투자자 수급 — 원천 없음(FINRA 약관으로 정지)</p>
      {:else if !flowRows.length}
        <p class="none">{flow.investor.blank_reason ?? flow.investor.status_reason ?? '장중 수급 값 없음'}</p>
      {:else}
        {#each flowRows as r (r.n)}
          <div class="fl" use:tip={r.tip}>
            <span class="fn">{r.n}</span>
            {#if r.v !== null}
              <span class="fb" aria-hidden="true"><i style:left={r.v >= 0 ? '50%' : `${50 - (Math.abs(r.v) / flowMax) * 50}%`} style:width="{(Math.abs(r.v) / flowMax) * 50}%" class:up={r.v > 0} class:down={r.v < 0}></i></span>
              <span class="fv tnum" class:up={r.v > 0} class:down={r.v < 0}>{sh.format(r.v)}</span>
            {:else}
              <span class="fw">{r.why}</span>
            {/if}
          </div>
        {/each}
        {#if flow.investor.status !== 'LIVE' && flow.investor.status_reason}<p class="dim">{flow.investor.status_reason}</p>{/if}
      {/if}
    </section>
  {/if}

  {#if next}
    <section class="blk" aria-label="다음 일정">
      <div class="hd rule"><h2>다음 일정</h2></div>
      {@render next()}
    </section>
  {/if}
</div>

<style>
  .rail {
    display: grid;
    gap: 20px;
    min-width: 0;
  }

  .blk {
    display: grid;
    gap: 0;
    min-width: 0;
  }

  .hd {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }

  .hd.rule {
    padding-bottom: 6px;
    border-bottom: 1px solid var(--line);
  }

  h2 {
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
  }

  .meta {
    font-family: var(--f-mono);
    font-size: var(--fs-12);
    color: var(--ink3);
  }


  .alert h2 {
    color: var(--crit);
  }

  .alert p {
    font-size: var(--fs-13);
    color: var(--ink);
    overflow-wrap: anywhere;
  }


  /* 셋업 줄 — 누르면 차트가 그 셋업 도형으로. 고른 줄 = 옅은 면(박스 아님). */




















  .lk {
    margin-left: auto;
    font-size: var(--fs-13);
    color: var(--ink2);
    text-decoration: none;
  }

  .lk:hover {
    color: var(--pt);
  }

  .kv {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto auto;
    gap: 0 16px;
    padding: 5px 0;
    font-size: var(--fs-14);
  }

  .kv .k {
    color: var(--ink3);
  }

  .fl {
    display: grid;
    grid-template-columns: 84px minmax(0, 1fr) 96px;
    gap: 10px;
    align-items: center;
    min-height: 28px;
    font-size: var(--fs-14);
  }

  .fn {
    color: var(--ink2);
  }

  .fb {
    position: relative;
    height: 8px;
    background: linear-gradient(var(--line2), var(--line2)) 50% 0 / 1px 100% no-repeat;
  }

  .fb i {
    position: absolute;
    top: 0;
    height: 8px;
    opacity: 0.8;
    background: var(--ink3);
  }

  .fb i.up {
    background: var(--up);
  }

  .fb i.down {
    background: var(--down);
  }

  .fv {
    text-align: right;
    font-family: var(--f-mono);
  }

  .fv.up {
    color: var(--up);
  }

  .fv.down {
    color: var(--down);
  }

  .fw {
    grid-column: 2 / -1;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .deep {
    margin-left: auto;
    border: 0;
    background: none;
    font: inherit;
    font-size: var(--fs-12);
    color: var(--ink2);
    cursor: pointer;
  }

  .deep:hover {
    color: var(--ink);
  }

  .none {
    padding-top: 6px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .dim {
    padding-top: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .more {
    justify-self: start;
    min-height: 32px;
    border: 0;
    background: none;
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink2);
    text-decoration: underline;
    text-underline-offset: 3px;
    cursor: pointer;
  }

  .more:focus-visible,
  .deep:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 1px;
  }

  @media (max-width: 760px) {
    h2 {
      font-size: 16px;
    }

    .meta {
      font-size: 13px;
    }

    .lk,
    .deep,
    .more {
      display: inline-flex;
      align-items: center;
      min-height: 44px;
      font-size: 14px;
    }

    .fl {
      grid-template-columns: 84px minmax(0, 1fr) 92px;
      min-height: 36px;
      font-size: 15px;
    }

    .dim,
    .fw {
      font-size: 13px;
    }

    .none {
      font-size: 14px;
    }
  }

</style>
