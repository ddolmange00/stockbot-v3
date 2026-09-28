<script lang="ts">
  /**
   * 관계망 그래프 한 벌(§21.2) — 캔버스 + 확대·축소·전체·선택으로 단추 + 정보 카드(PC 오른쪽 · 폰 아래 시트).
   * 관계망 서브탭과 종목분석 관계·섹터 탭이 같이 쓴다. 선택은 이름(`SelKey`)으로 들고 있어 시장 범위를 바꿔도 남는다.
   * **클릭 = 선택**, 카메라는 [전체]·[선택으로]·[그림에서 보기]·`focus` 요청(검색·종목분석 진입)만 옮긴다.
   */
  import type { AtlasMarket } from '../../data/atlas';
  import ConstellationCanvas from './ConstellationCanvas.svelte';
  import InfoCard from './InfoCard.svelte';
  import { viewport } from './narrow.svelte';
  import { toKey, toSel, type ColorBasis, type Selection, type SelKey, type World } from './constellation';

  let {
    world,
    fitKey,
    window,
    basis,
    showSpans,
    selected = $bindable(null),
    focus = null,
    height = 620,
    label,
    onopen,
    onquick,
  }: {
    world: World;
    /** 바뀌면 전체 보기(시장 범위). */
    fitKey: string;
    window: number;
    basis: ColorBasis;
    showSpans: boolean;
    selected?: SelKey;
    /** 카메라를 옮길 요청(값이 바뀔 때마다 한 번) — 검색·종목분석 진입. */
    focus?: { key: SelKey; seq: number } | null;
    height?: number;
    label: string;
    onopen: (market: AtlasMarket, code: string) => void;
    onquick: (market: AtlasMarket, code: string, el: HTMLElement) => void;
  } = $props();

  const selection = $derived<Selection>(toSel(world, selected));
  let canvasRef = $state<ReturnType<typeof ConstellationCanvas> | null>(null);

  const narrow = $derived(viewport.narrow);
  // 폰: 화면 높이의 62%(페이지 세로 스크롤 여유를 남긴다).
  const canvasHeight = $derived(narrow ? Math.max(360, Math.round(viewport.height * 0.62)) : height);

  // 명시적 카메라 요청(검색 결과 · 종목분석 진입) — 선택도 그것으로.
  let lastFocus = -1;
  $effect(() => {
    const f = focus;
    const c = canvasRef;
    if (!f || !c || f.seq === lastFocus) return;
    const sel = toSel(world, f.key);
    if (!sel) return;
    lastFocus = f.seq;
    selected = f.key;
    queueMicrotask(() => c.fitSelection(sel));
  });

  function choose(sel: Selection): void {
    selected = toKey(world, sel);
  }

  function look(sel: Selection): void {
    canvasRef?.fitSelection(sel);
  }

  function openNode(i: number): void {
    const n = world.nodes[i];
    if (n) onopen(n.market, n.row.code);
  }

  function keydown(e: KeyboardEvent): void {
    if (e.key === 'Escape' && selected !== null) selected = null;
  }
</script>

<svelte:window onkeydown={keydown} />

<div class="gv" class:has-sel={selection !== null}>
  <div class="stage" class:narrow>
    {#if world.nodes.length === 0}
      <p class="muted empty">그릴 종목이 없습니다 — {world.docs.KR?.blank_reason ?? world.docs.US?.blank_reason ?? '그래프 원천을 아직 받지 못함'}</p>
    {:else}
      <ConstellationCanvas bind:this={canvasRef} {world} {window} {basis} {selection} {showSpans} height={canvasHeight} {label} {fitKey} onselect={choose} onopen={openNode} />
      <div class="zoom" role="group" aria-label="보기">
        <button type="button" aria-label="확대" onclick={() => canvasRef?.zoomBy(1.6)}>+</button>
        <button type="button" aria-label="축소" onclick={() => canvasRef?.zoomBy(1 / 1.6)}>−</button>
        <button type="button" class="wide" onclick={() => canvasRef?.fitAll()}>전체</button>
        {#if selection}<button type="button" class="wide" onclick={() => canvasRef?.fitSelection(selection)}>선택으로</button>{/if}
      </div>
    {/if}
  </div>
  {#if selection}
    <div class="side" class:sheet={narrow}>
      <InfoCard {world} {selection} {window} {basis} onselect={choose} onlook={look} {onopen} {onquick} onclose={() => (selected = null)} />
    </div>
  {:else if !narrow}
    <div class="side hint">
      <p class="muted">점·분야·섹터를 누르면 여기에 정보가 나옵니다.</p>
    </div>
  {/if}
</div>

<style>
  .gv {
    display: grid;
    grid-template-columns: minmax(0, 8fr) minmax(0, 4fr);
    gap: var(--sp-16);
    min-width: 0;
  }

  .stage {
    position: relative;
    min-width: 0;
  }

  .zoom {
    position: absolute;
    top: 8px;
    right: 8px;
    display: flex;
    gap: 4px;
    -webkit-user-select: none;
    user-select: none;
  }

  .zoom button {
    min-width: 40px;
    height: 40px;
    padding: 0 8px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    background: color-mix(in srgb, var(--bg) 82%, transparent);
    color: var(--ink);
    font-size: var(--fs-15);
  }

  /* 폰: 확대 단추를 그림 위에 겹치지 않고 그림 위 한 줄로(섹터 이름을 가리지 않게). */
  .stage.narrow {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .stage.narrow .zoom {
    position: static;
    order: -1;
    justify-content: flex-end;
  }

  .zoom .wide {
    font-size: var(--fs-13);
  }

  .side {
    min-width: 0;
    max-height: 760px;
    overflow-y: auto;
  }

  .hint {
    align-self: start;
  }

  .muted {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .empty {
    padding: 24px 0;
  }

  @media (max-width: 1100px) {
    .gv {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  /* 폰: 카드는 아래 시트(페이지는 그대로 스크롤된다). */
  .sheet {
    position: fixed;
    left: 0;
    right: 0;
    bottom: 0;
    max-height: 58vh;
    padding: 10px 14px calc(12px + env(safe-area-inset-bottom));
    background: var(--s1);
    border-top: 1px solid var(--line2);
    border-radius: 12px 12px 0 0;
    box-shadow: 0 -8px 24px rgb(0 0 0 / 0.35);
    z-index: 30;
    overscroll-behavior: contain;
  }
</style>
