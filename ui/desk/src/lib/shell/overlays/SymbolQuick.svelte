<script lang="ts">
  /**
   * P-01 종목 퀵 드로어 본문(§6 · §19 `ui.symbol_quick.v1` 한 번 요청, 목표 20KB 이내) —
   * ① 머리(섹터·분석 기준가·세션·as-of) ② 미니 차트 60일 + 봇 레벨 ③ 봇 좌표(러너 시나리오 상태·보유·최근 미진입) ④ 해석(최신 공시 4단)
   * ⑤ 최근 이벤트 3 ⑥ 관계 상위 3(§21 소속 묶음마다 시총 큰 순 3 — 서버 선별 그대로, 세기·점수 없음). 값은 서버 그대로, 없는 칸은 서버 사유.
   * 처음 열 때 받는다(셸 첫 청크에 차트 코드가 섞이지 않게 — SymbolDrawer 가 지연 로드).
   */
  import { reasonText } from '../../blank';
  import type { RuntimeMarket } from '../../data/runtime';
  import { desk, watchLive } from '../../data/client.svelte';
  import { SESSION_LABEL, type Session } from '../../data/live';
  import { priceText, signedPct } from '../../pages/analysis/view';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import CandleChart from '../../pages/analysis/CandleChart.svelte';
  import OutlookLine from '../../pages/analysis/OutlookLine.svelte';
  import { InstrumentQuery } from '../../pages/analysis/query.svelte';
  import { field, levelsOf, numberText } from '../../pages/analysis/view';
  import { steps } from '../../pages/brief/event';
  import { decimalText } from '../../pages/auto/view';
  import { groupLabel, mcapText } from '../../pages/atlas/view';
  import Term from '../../widgets/Term.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import StaleChip from '../../widgets/state/StaleChip.svelte';
  import { overlays } from '../overlay.svelte';
  import type { ChartOverlays } from '../../data/instrument';
  import { candidatesPath } from '../../nav';
  import { router } from '../../router.svelte';
  import { defaultSetupKey, itemKey, setupAge, setupBotCell, setupName, stateShort, withHeldX } from '../../pages/analysis/setups';
  import { viewport } from '../viewport.svelte';
  import { tip } from '../tooltip.svelte';
  import { plainReason } from './runtimePhone';

  let { market, code }: { market: RuntimeMarket; code: string } = $props();

  const q = new InstrumentQuery<{ kind: 'quick'; market: RuntimeMarket; symbol: string }>();
  // 드로어가 열려 있는 동안 이 종목의 현재가를 수집기에 요청한다(닫으면 거둔다 — 아래 페이지의 종목으로 돌아간다).
  $effect(() => watchLive(market, code, 1));
  const liveQuote = $derived(desk.live && desk.live.market === market && desk.live.symbol === code ? desk.live.quote : null);
  const req = $derived({ kind: 'quick' as const, market, symbol: code });
  $effect(() => q.set(req));

  const d = $derived(q.state.env?.data ?? null);
  const snap = $derived(d?.header?.snapshot ?? null);
  const levels = $derived(d ? levelsOf(d.bot.card ? [d.bot.card] : [], d.bot.positions) : []);
  const lead = $derived(d?.lead_disclosure ?? null);
  // 미니 차트의 셋업(정민님 10-19 시안 — 60일 차트 + 셋업 도형 + 봇 한 줄). 서버 순서의 첫 살아 있는 셋업 하나만 그린다.
  // O-24c: 보유 로트가 있는 후보의 러너 X 는 그 로트의 X′(보유 줄 `x`).
  const miniSetups = $derived(withHeldX(d?.mini.setups ?? null, d?.bot.positions ?? []));
  const setupKey = $derived(defaultSetupKey(miniSetups?.items));
  const setupItem = $derived(miniSetups?.items?.find((i) => itemKey(i) === setupKey) ?? null);
  /** 미니 차트가 그리는 겹침 — 셋업만(다른 겹침 칸은 비움, 미니 계약에 없다). */
  const miniOverlays = $derived(miniSetups ? ({ setups: miniSetups, change_pct: [], ma: [], ema: [], avwap: [] } as unknown as ChartOverlays) : null);
  const autoHref = $derived(router.href(candidatesPath(market)));
  const leadSteps = $derived(lead ? steps(lead.interpretation, lead.reaction).slice(1) : []);

  // 일봉 색인이 데워지는 중이면(§19) 잠시 뒤 다시 묻는다(20번까지).
  let retries = 0;
  $effect(() => {
    if (!d || d.mini.completeness === 'COMPLETE' || retries >= 20) return;
    const timer = setTimeout(() => {
      retries += 1;
      q.reload(req);
    }, 1500);
    return () => clearTimeout(timer);
  });

  function openEvent(id: string) {
    overlays.open('modal', { type: 'instrumentEvent', market, symbol: code, id });
  }

  // 묶음 종류 이름(§21 link_kinds 와 같은 말).
  const KIND_WORD: Record<string, string> = { SECTOR: '같은 업종', INDUSTRY: '같은 세부 업종', SECTOR_ETF: '같은 섹터 ETF' };

  function openRelated(m: RuntimeMarket, c: string) {
    overlays.open('drawer', { type: 'symbol', market: m, code: c });
  }
</script>

{#if d}
  <section class="blk" aria-label="머리">
    <p class="row">
      {#if d.header?.sector}<span class="chip">{d.header.sector}</span>{/if}
      {#if d.header?.industry}<span class="dim">{d.header.industry}</span>{/if}
      {#if d.header?.corp_class}<span class="dim"><Term domain="exchange" code={d.header.corp_class} /></span>{/if}
    </p>
    {#if snap && field(snap.value, 'price') !== null}
      <p class="row">
        <span class="px tnum">{numberText(field(snap.value, 'price'))}</span>
        <span class="dim">분석 기준가</span>
        {#if field(snap.value, 'price_session')}<span class="dim"><Term domain="priceSession" code={field(snap.value, 'price_session') as string} /></span>{/if}
        {#if snap.health === 'STALE'}<StaleChip asOf={snap.as_of} />{:else if typeof field(snap.value, 'price_as_of') === 'string'}<span class="dim tnum">as-of {kstStamp(field(snap.value, 'price_as_of') as string, now.minute)}</span>{/if}
      </p>
      {#if liveQuote?.price}
        <p class="row">
          <span class="px tnum">{priceText(liveQuote.price)}</span>
          {#if liveQuote.change_pct !== null}<span class="tnum" class:up={liveQuote.change_pct > 0} class:down={liveQuote.change_pct < 0}>{signedPct(liveQuote.change_pct)}</span>{/if}
          <span class="dim">현재가 · {liveQuote.session ? SESSION_LABEL[liveQuote.session as Session] : '장 닫힘'}{liveQuote.price_received_at ? ` · ${kstStamp(liveQuote.price_received_at, now.minute)}` : ''}</span>
        </p>
      {/if}
    {:else}
      <Blank reason={d.analysis_blank_reason ?? snap?.blank_reason ?? null} compact />
    {/if}
  </section>

  <section class="blk" aria-label="종합 전망">
    <OutlookLine {market} symbol={code} />
  </section>

  <section class="blk" aria-label="미니 차트">
    {#if d.mini.bars && d.mini.bars.length}
      <CandleChart bars={d.mini.bars} {levels} height={150} interactive={false} initialSpan={60} overlays={miniOverlays} show={{ setups: !!setupItem }} setupFocus={setupKey} label="{code} 최근 일봉 {d.mini.bars.length}개" />
      {#if setupItem}
        {@const cell = setupBotCell(setupItem, miniSetups?.runner_source ?? null)}
        <p class="row setup">
          {#if viewport.narrow}<span class="st" use:tip={setupItem.state}>{stateShort(setupItem)}</span>{:else}<span class="st">{stateShort(setupItem)} <span class="mono">{setupItem.state ?? '—'}</span></span>{/if}
          <span>{setupName(setupItem)}</span>
          <span class:on={cell.on}>{cell.text}</span>
          <a class="ev" href={autoHref}>자동매매</a>
          {#if setupAge(setupItem)}<span class="dim">{setupAge(setupItem)}</span>{/if}
        </p>
      {/if}
      <p class="dim tnum">일봉 {d.mini.bars.length}개 · 마지막 거래일 {d.mini.last_trade_date ?? '—'}{levels.length ? ' · 선 = 러너 레벨' : ''}</p>
      {#if d.mini.completeness === 'PARTIAL'}<p class="warn">{d.mini.completeness_blank_reason}</p>{/if}
    {:else}
      <Blank reason={d.mini.bars_blank_reason} compact />
    {/if}
  </section>

  <section class="blk" aria-label="봇 좌표">
    <h3>봇 좌표</h3>
    {#if d.bot.tracked === false}
      <p class="dim">{d.bot.tracked_blank_reason}</p>
    {:else if d.bot.runtime_source.status !== 'READY'}
      <p class="warn">러너 {say('runtimeSource', d.bot.runtime_source.status, d.bot.runtime_source.status)} — {reasonText(d.bot.runtime_source.blank_reason)}</p>
    {/if}
    {#if d.bot.card}
      {@const c = d.bot.card.candidate}
      <p class="row">
        <span class="slot mono">{d.bot.card.slot}</span>
        {#if viewport.narrow}<Term domain="strategy" code={c.strategy_id} />{:else}<span>{c.strategy_id}</span>{/if}
        <span><Term domain="candidateState" code={c.state} />{#if c.entry_state} · <Term domain="entryState" code={c.entry_state} />{/if}</span>
        {#if c.scenario}<span class="tnum">진입 {decimalText(c.scenario.entry)}{c.scenario.stop ? ` · 손절 ${decimalText(c.scenario.stop)}` : ''}{c.scenario.target ? ` · 목표 ${decimalText(c.scenario.target)}` : ''}</span>{/if}
      </p>
      {#if d.bot.scenario_cards_total_count > 1}<p class="dim">러너 셋업 {d.bot.scenario_cards_total_count}건 — 전부는 자동매매</p>{/if}
    {:else}
      <p class="dim">러너 셋업 — {reasonText(d.bot.scenario_blank_reason)}</p>
    {/if}
    <p class="row">
      <span>열린 후보 {d.bot.open_count ?? '—'}</span>
      <span>러너 보유 {d.bot.positions.length ? `${d.bot.positions.length}건` : '없음 — 0건'}</span>
    </p>
  </section>

  <section class="blk" aria-label="해석">
    <h3>해석 — 최신 공시(원문 기반)</h3>
    {#if lead}
      <button type="button" class="ev" onclick={() => openEvent(lead.id)}>{lead.title ?? lead.id}</button>
      {#each leadSteps as s (s.label)}
        {#if s.lines.length}<p class="step"><span class="sk">{s.label}</span> {s.lines[0]}</p>{/if}
      {/each}
      {#if lead.interpretation?.blank_reason}<p class="dim">{lead.interpretation.blank_reason}</p>{/if}
    {:else}
      <Blank reason={d.analysis_blank_reason ?? '공시 없음'} compact />
    {/if}
  </section>

  <section class="blk" aria-label="최근 이벤트">
    <h3>최근 이벤트</h3>
    {#each d.recent_events as e (e.id)}
      <p class="row">
        <span class="dim tnum">{e.at ? kstStamp(e.at, now.minute) : (e.date ?? '')}</span>
        <button type="button" class="ev" onclick={() => openEvent(e.id)}>{e.title ?? e.id}</button>
      </p>
    {:else}
      <p class="dim">최근 이벤트 없음</p>
    {/each}
  </section>

  <section class="blk" aria-label="관계">
    <h3>관계 상위 3 <span class="dim">· 같은 묶음 소속 · 시총 큰 순(세기 아님)</span></h3>
    {#if d.relations}
      {@const rel = d.relations}
      {#each rel.groups as g (g.kind + g.code)}
        <p class="row">
          <span class="dim">{KIND_WORD[g.kind] ?? g.kind} · {groupLabel(g)}{g.connects ? ` · ${g.peer_count}종목` : ''}</span>
          {#if !g.connects}
            <span class="dim">{g.blank_reason ?? '잇지 않는 묶음'}</span>
          {:else if g.top.length === 0}
            <span class="dim">같은 묶음의 다른 종목 없음</span>
          {:else}
            {#each g.top as m (m.code)}
              <button type="button" class="ev" onclick={() => openRelated(market, m.code)}>{m.name} <span class="dim mono">{m.code}</span>{#if mcapText(m.mcap, rel.mcap_unit)} <span class="dim tnum">{mcapText(m.mcap, rel.mcap_unit)}</span>{/if}</button>
            {/each}
          {/if}
        </p>
      {:else}
        <p class="dim">소속 묶음 없음</p>
      {/each}
      {#each rel.links as l (l.other.code)}
        <p class="row">
          <span class="dim">연계 자산{l.label ? ` · ${l.label}` : ''}</span>
          {#if l.other.market}<button type="button" class="ev" onclick={() => l.other.market && openRelated(l.other.market, l.other.code)}>{l.other.name ?? l.other.code} <span class="dim mono">{l.other.code}</span></button>{:else}<span>{l.other.code}</span>{/if}
        </p>
      {/each}
      {#if rel.links.length === 0 && rel.links_blank_reason}{#if viewport.narrow}<p class="dim" use:tip={rel.links_blank_reason}>연계 자산 — {plainReason(rel.links_blank_reason)}</p>{:else}<p class="dim">연계 자산 — {rel.links_blank_reason}</p>{/if}{/if}
    {:else}
      <Blank reason={d.relations_blank_reason} compact />
    {/if}
  </section>
  {#if q.state.error}<ErrorState error={q.state.error} pending={q.state.pending} onretry={() => q.reload(req)} compact />{/if}
{:else if q.state.error}
  <ErrorState error={q.state.error} pending={q.state.pending} onretry={() => q.reload(req)} />
{:else}
  <SkLines lines={10} />
{/if}

<style>
  .blk {
    display: grid;
    gap: 6px;
    padding: 12px 0;
    border-top: 1px solid var(--line);
  }

  .blk:first-child {
    border-top: none;
    padding-top: 0;
  }

  h3 {
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink3);
  }

  .setup {
    font-size: var(--fs-13);
  }

  .setup .st {
    font-weight: 600;
    color: var(--pt);
  }

  .setup .on {
    font-weight: 600;
    color: var(--pt);
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
    font-size: var(--fs-14);
    color: var(--ink);
  }

  .px {
    font-size: var(--fs-18);
    font-weight: 600;
  }

  .chip {
    padding: 1px 6px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
  }

  .slot {
    font-weight: 600;
    color: var(--ink);
  }

  .dim {
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .warn {
    font-size: var(--fs-13);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .ev {
    text-align: left;
    font-size: var(--fs-14);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .ev:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .step {
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .sk {
    color: var(--ink3);
    margin-right: 6px;
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  /* 폰 — 소제목 · 보조 글 13px 하한은 그대로, 목록 단추(공시 · 이벤트 · 관계 종목)는 손가락 크기(44px) · 읽기 15px. */
  @media (max-width: 760px) {
    h3 {
      font-size: 15px;
      font-weight: 600;
      color: var(--ink);
    }

    .row {
      font-size: 15px;
    }

    .ev {
      min-height: 44px;
      font-size: 15px;
    }

    .step {
      font-size: 14px;
    }
  }
</style>
