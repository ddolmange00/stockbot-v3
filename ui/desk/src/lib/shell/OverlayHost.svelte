<script lang="ts">
  /**
   * 오버레이 층 — 스택(드로어 → 모달 → 팝오버)과 툴팁 하나를 그린다. 팝오버는 바깥을 누르면 닫힌다.
   * 브리핑 모달(P-06 이벤트 · P-07 섹터 퀵)은 처음 열 때 받는다(지연 로드) — 셸 첫 청크에 브리핑 코드가 섞이지 않게.
   */
  import CommandPalette from './CommandPalette.svelte';
  import { overlays } from './overlay.svelte';
  import AlertDrawer from './overlays/AlertDrawer.svelte';
  import CautionDrawer from './overlays/CautionDrawer.svelte';
  import InterestDrawer from './overlays/InterestDrawer.svelte';
  import FearGreedPopover from './overlays/FearGreedPopover.svelte';
  import LakeIndexPopover from './overlays/LakeIndexPopover.svelte';
  import IndexPopover from './overlays/IndexPopover.svelte';
  import MoreSheet from './overlays/MoreSheet.svelte';
  import SafetyDrawer from './overlays/SafetyDrawer.svelte';
  import SymbolDrawer from './overlays/SymbolDrawer.svelte';
  import SearchPanel from './SearchPanel.svelte';
  import { TOOLTIP_ID, tooltip } from './tooltip.svelte';

  // 모듈 약속은 한 번만 만든다(다시 열 때 이미 받은 모듈을 쓴다).
  let eventModal: ReturnType<typeof loadEventModal> | null = null;
  let sectorModal: ReturnType<typeof loadSectorModal> | null = null;
  function loadEventModal() {
    return import('./overlays/EventModal.svelte');
  }
  function loadSectorModal() {
    return import('./overlays/SectorModal.svelte');
  }
  const eventModule = () => (eventModal ??= loadEventModal());
  const sectorModule = () => (sectorModal ??= loadSectorModal());
  // 오늘 보드 E 달력 날짜 팝오버 — 브리핑 청크 몫이라 처음 열 때 받는다.
  let calendarDay: ReturnType<typeof loadCalendarDay> | null = null;
  function loadCalendarDay() {
    return import('../pages/brief/CalendarDayPopover.svelte');
  }
  const calendarDayModule = () => (calendarDay ??= loadCalendarDay());
  // §16 러너 원천 드로어(P-02·03·04·05) — 자동매매 페이지에서 처음 열 때 받는다.
  let runtimeDrawer: ReturnType<typeof loadRuntimeDrawer> | null = null;
  function loadRuntimeDrawer() {
    return import('./overlays/RuntimeDrawer.svelte');
  }
  const runtimeModule = () => (runtimeDrawer ??= loadRuntimeDrawer());
  // P-09 비교 모달 — 시장 후보 페이지에서 처음 열 때 받는다.
  let compareModal: ReturnType<typeof loadCompareModal> | null = null;
  function loadCompareModal() {
    return import('./overlays/CompareModal.svelte');
  }
  const compareModule = () => (compareModal ??= loadCompareModal());
  // §19 종목분석 P-06(종목 공시·뉴스 한 건) — 처음 열 때 받는다.
  let instrumentEventModal: ReturnType<typeof loadInstrumentEventModal> | null = null;
  function loadInstrumentEventModal() {
    return import('./overlays/InstrumentEventModal.svelte');
  }
  const instrumentEventModule = () => (instrumentEventModal ??= loadInstrumentEventModal());
  // 포지션 창(정민님 10-22) — 자동매매 보유 표에서 처음 열 때 받는다.
  let holdingModal: ReturnType<typeof loadHoldingModal> | null = null;
  function loadHoldingModal() {
    return import('./overlays/HoldingModal.svelte');
  }
  const holdingModule = () => (holdingModal ??= loadHoldingModal());
  // §21 P-13 리포트·지식 드로어 — 지도·자료실에서 처음 열 때 받는다.
  let atlasDrawer: ReturnType<typeof loadAtlasDrawer> | null = null;
  function loadAtlasDrawer() {
    return import('../pages/atlas/AtlasItemDrawer.svelte');
  }
  const atlasModule = () => (atlasDrawer ??= loadAtlasDrawer());
  // §22 P-11 운영 명령 확인 모달 — 처음 열 때 받는다.
  let commandModal: ReturnType<typeof loadCommandModal> | null = null;
  function loadCommandModal() {
    return import('./overlays/CommandModal.svelte');
  }
  const commandModule = () => (commandModal ??= loadCommandModal());

  function onPointerDown(event: PointerEvent) {
    const top = overlays.top;
    if (!top || top.kind !== 'popover') return;
    const target = event.target instanceof Element ? event.target : null;
    if (target?.closest('[data-overlay]')) return;
    overlays.close(top.id, false);
  }

  let tipWidth = $state(0);

  const tipPos = $derived.by(() => {
    const r = tooltip.rect;
    if (!r) return null;
    const vw = window.innerWidth;
    const below = r.bottom + 8;
    const top = below + 60 > window.innerHeight ? r.top - 8 : below;
    const half = tipWidth / 2;
    const left = Math.min(Math.max(8 + half, r.left + r.width / 2), vw - 8 - half);
    return { top, left, above: top < r.top };
  });
</script>

<svelte:window onpointerdown={onPointerDown} />

{#each overlays.stack as entry (entry.id)}
  {#if entry.content.type === 'palette'}
    <SearchPanel {entry}>
      <CommandPalette {entry} />
    </SearchPanel>
  {:else if entry.content.type === 'symbol'}
    <SymbolDrawer {entry} market={entry.content.market} code={entry.content.code} />
  {:else if entry.content.type === 'caution'}
    <CautionDrawer {entry} focus={entry.content.focus} />
  {:else if entry.content.type === 'safety'}
    <SafetyDrawer {entry} />
  {:else if entry.content.type === 'alerts'}
    <AlertDrawer {entry} />
  {:else if entry.content.type === 'interest'}
    <InterestDrawer {entry} market={entry.content.market} symbol={entry.content.symbol} />
  {:else if entry.content.type === 'index'}
    <IndexPopover {entry} itemKey={entry.content.key} />
  {:else if entry.content.type === 'fearGreed'}
    <FearGreedPopover {entry} market={entry.content.market} />
  {:else if entry.content.type === 'lakeIndex'}
    <LakeIndexPopover {entry} name={entry.content.name} />
  {:else if entry.content.type === 'calendarDay'}
    {@const c = entry.content}
    {#await calendarDayModule() then m}
      <m.default {entry} date={c.date} market={c.market} />
    {:catch e}
      {@render loadFailed(entry.id, '일정 달력 팝오버', e)}
    {/await}
  {:else if entry.content.type === 'more'}
    <MoreSheet {entry} />
  {:else if entry.content.type === 'event'}
    {@const c = entry.content}
    {#await eventModule() then m}
      <m.default {entry} source={c.source} id={c.id} />
    {:catch e}
      {@render loadFailed(entry.id, 'P-06 이벤트 모달', e)}
    {/await}
  {:else if entry.content.type === 'runtimeCandidate' || entry.content.type === 'runtimePosition' || entry.content.type === 'runtimeLane' || entry.content.type === 'runtimeNoTrade'}
    {@const c = entry.content}
    {#await runtimeModule() then m}
      {#key c}
        <m.default {entry} content={c} />
      {/key}
    {:catch e}
      {@render loadFailed(entry.id, '러너 원천 드로어', e)}
    {/await}
  {:else if entry.content.type === 'atlasItem'}
    {@const c = entry.content}
    {#await atlasModule() then m}
      {#key c}
        <m.default {entry} source={c.source} id={c.id} />
      {/key}
    {:catch e}
      {@render loadFailed(entry.id, 'P-13 리포트·지식 드로어', e)}
    {/await}
  {:else if entry.content.type === 'sector'}
    {@const c = entry.content}
    {#await sectorModule() then m}
      <m.default {entry} market={c.market} sector={c.sector} />
    {:catch e}
      {@render loadFailed(entry.id, 'P-07 섹터 퀵', e)}
    {/await}
  {:else if entry.content.type === 'compare'}
    {#await compareModule() then m}
      <m.default {entry} />
    {:catch e}
      {@render loadFailed(entry.id, 'P-09 비교', e)}
    {/await}
  {:else if entry.content.type === 'command'}
    {@const c = entry.content}
    {#await commandModule() then m}
      <m.default {entry} kind={c.kind} scope={c.scope} />
    {:catch e}
      {@render loadFailed(entry.id, 'P-11 운영 명령 확인', e)}
    {/await}
  {:else if entry.content.type === 'instrumentEvent'}
    {@const c = entry.content}
    {#await instrumentEventModule() then m}
      <m.default {entry} market={c.market} symbol={c.symbol} id={c.id} />
    {:catch e}
      {@render loadFailed(entry.id, 'P-06 종목 공시·뉴스 모달', e)}
    {/await}
  {:else if entry.content.type === 'holding'}
    {@const c = entry.content}
    {#await holdingModule() then m}
      <m.default {entry} market={c.market} id={c.id} symbol={c.symbol} name={c.name} broker={c.broker} brokerWhy={c.brokerWhy} />
    {:catch e}
      {@render loadFailed(entry.id, '포지션 창', e)}
    {/await}
  {/if}
{/each}

{#snippet loadFailed(id: number, what: string, e: unknown)}
  <div class="load-failed" role="alert" data-overlay>
    <p>{what}을 불러오지 못했습니다 — {e instanceof Error ? e.message : String(e)}</p>
    <button type="button" onclick={() => overlays.close(id)}>닫기</button>
  </div>
{/snippet}

<div
  id={TOOLTIP_ID}
  class="tooltip"
  class:above={tipPos?.above}
  role="tooltip"
  hidden={!tooltip.text || !tipPos}
  style:top={tipPos ? `${tipPos.top}px` : undefined}
  style:left={tipPos ? `${tipPos.left}px` : undefined}
  bind:offsetWidth={tipWidth}
>
  {tooltip.text ?? ''}
</div>

<style>
  .tooltip {
    position: fixed;
    z-index: var(--z-tooltip);
    max-width: min(360px, calc(100vw - 16px));
    padding: 6px 10px;
    translate: -50% 0;
    background: var(--s3);
    color: var(--ink);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    box-shadow: var(--shadow-overlay);
    font-size: var(--fs-13);
    line-height: 1.45;
    pointer-events: none;
    white-space: normal;
  }

  .tooltip.above {
    translate: -50% -100%;
  }

  .load-failed {
    position: fixed;
    left: 50%;
    top: 96px;
    z-index: var(--z-modal);
    translate: -50% 0;
    display: flex;
    align-items: center;
    gap: 12px;
    max-width: min(560px, calc(100vw - 32px));
    padding: 12px 16px;
    background: var(--s2);
    border: 1px solid var(--line2);
    border-radius: var(--r-panel);
    box-shadow: var(--shadow-overlay);
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .load-failed button {
    flex: none;
    padding: 2px 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
  }

  .tooltip[hidden] {
    display: none;
  }
</style>
