<script lang="ts">
  /**
   * 브리핑 › 시장 지도 — 보기 둘(`mapView.ts`): **지도**(트리맵, 기본 — DESK-1018 §3.2, 정민님 2026-10-18 결정 9) · **흐름**(흐름 지도 —
   * plan/UI.md §5.7.1; 로테이션 히트맵 · 분기 펀드는 흐름 안의 표시 전환). 2026-10-21 정민님 "시장지도에도 흐름이 있는데 흐름·회전 탭이
   * 왜 또 있지" — 흐름·회전 탭을 지우고 이 한 화면에 모았다. 고른 보기는 주소 `?view=` 와 브라우저 저장 한 열쇠.
   * 시장은 브리핑 머리의 국장 · 미장(`market`)을 따른다.
   *
   * **지도 안 관계망**(2026-11-03 정민님 "관계망 탭을 따로 두지 말고 시장지도에서 종목 눌렀을 때 바로 저 화면으로" — 시안 A 이어 붙이기):
   * 주소 `?focus=<시장>:<종목>` 이 있으면 이 탭 안에서 그 종목의 관계망(RelationFocus)을 지도 위에 연다. 흐름 지도의 종목 원 · 트리맵의 종목 칸을
   * 누르면 그 원(칸은 원으로 바뀌며)이 관계망 가운데 노드로 옮겨 가고(FLIP 대역 — focus/morph.ts), 나머지 지도는 제자리에서 흐려지고, 이웃이 가운데에서 퍼진다.
   * [← 시장 지도] · Esc · 브라우저 뒤로 = 거꾸로(가운데 노드가 그 원 자리로, 지도가 다시 나타남). 전환 도중 뒤로 = 지금 값에서 되돌아간다.
   * 새로고침 · 공유 링크 · 다른 화면에서 온 주소는 전환 없이 바로 연다. 경로가 같은 쿼리 이동이라 페이지 이동 전환(motion.css)은 걸리지 않는다.
   * 지도는 관계망이 열려 있는 동안에도 그대로 둔다(접어 숨김 — 캔버스 크기가 그대로라 돌아갈 원 자리 · 단계 · 회전 응답이 남는다).
   */
  import { tick, untrack } from 'svelte';
  import { demandTopics, desk } from '../../data/client.svelte';
  import type { AtlasMarket } from '../../data/atlas';
  import type { AtlasTopicId } from '../../data/protocol';
  import { mapFocusValue, parseMapFocus, type MapFocus } from '../../nav';
  import { reducedMotion } from '../../shell/motion';
  import { overlays } from '../../shell/overlay.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import FlowMap from './flow/FlowMap.svelte';
  import RelationFocus from './focus/RelationFocus.svelte';
  import { EASE, fx, fxAnimations, mapFocus, markOf, morphPlan, mountGhost, MOTION, type Mark } from './focus/morph';
  import { router } from '../../router.svelte';
  import { atlasSelection } from './selection.svelte';
  import TreemapView from './treemap/TreemapView.svelte';
  import { MAP_VIEWS, loadMapView, saveMapView, type MapView } from './mapView';

  let {
    market: driven,
  }: {
    /** 브리핑 시장(v2 — 주면 이 화면은 시장 선택을 그리지 않고 브리핑 머리의 국장 · 미장을 따른다). */
    market?: AtlasMarket;
  } = $props();

  /** 흐름 지도 진입 주소(`/brief/map/:시장(/:이름)` — 브리핑 섹터 구역 · 섹터 퀵이 맡긴 자리). */
  const deepLink = () => {
    const r = router.route;
    return r.kind === 'page' && r.page === 'brief' && r.tab === 'map' && r.market !== null;
  };
  let view = $state<MapView>(loadMapView(deepLink()));
  // 이미 이 탭에 있는데 다른 주소로 다시 오면(섹터 퀵 → `/brief/map/:시장/:이름?view=flow`) 그 주소의 보기로 — `?view=` 가 먼저.
  $effect(() => {
    const link = deepLink();
    untrack(() => (view = loadMapView(link)));
  });
  function pick(v: MapView) {
    view = v;
    saveMapView(v);
  }
  const MARKETS = [
    { id: 'KR' as const, label: '국장' },
    { id: 'US' as const, label: '미장' },
  ];

  // 브리핑 시장을 따를 때: 브리핑 → 지도(시장 바꿈), 지도 안에서 다른 시장으로 건너가면(흐름 주소 · 짝 종목) → 브리핑 시장도.
  $effect(() => {
    if (driven !== undefined) atlasSelection.market = driven;
  });
  $effect(() => {
    const m = atlasSelection.market;
    if (untrack(() => driven) !== undefined && m !== untrack(() => driven)) router.setBriefMarket(m);
  });
  const market = $derived(atlasSelection.market);
  const graphTopic = $derived<AtlasTopicId>(market === 'KR' ? 'atlasGraphKr' : 'atlasGraphUs');
  const intradayTopic = $derived<AtlasTopicId>(market === 'KR' ? 'atlasIntradayKr' : 'atlasIntradayUs');
  $effect(() => {
    // 국장 시장 폭(요약 줄) = ui.market_context.v1 kr_breadth_* — 지도가 직접 세지 않는다.
    if (view === 'map') return demandTopics('atlas-treemap', market === 'KR' ? [graphTopic, intradayTopic, 'marketContext'] : [graphTopic, intradayTopic]);
  });
  const gState = $derived(market === 'KR' ? desk.atlasGraphKr : desk.atlasGraphUs);
  const iState = $derived(market === 'KR' ? desk.atlasIntradayKr : desk.atlasIntradayUs);

  // ─── 지도 안 관계망(`?focus=`) ───
  const focus = $derived(parseMapFocus(new URLSearchParams(router.search).get('focus')));
  const focusKey = $derived(focus ? `${focus.market ?? ''}:${focus.code ?? ''}` : null);
  /** 그려 둔 관계망(지도로 돌아가는 전환 동안에도 남는다). */
  let shown = $state<{ market: AtlasMarket; code: string | null } | null>(null);
  /** 관계망이 자리 잡아 지도를 접었는지 — 접힌 지도 = 높이 0 · 숨김(폭 · 캔버스 크기는 그대로). */
  let folded = $state(false);
  /** 지도로 돌아가는 중(관계망은 누름 · 포커스를 받지 않고 새 퍼짐을 시작하지 않는다). */
  let leaving = $state(false);
  /** 이웃이 퍼지기 시작할 시각(관계망에 넘김) — 열기 전환 때만. */
  let bloomAt = $state<number | null>(null);
  let mapEl = $state<HTMLDivElement>();
  let netEl = $state<HTMLDivElement>();
  /** 지도 기록 위에 쌓인 관계망인지 — 그러면 [← 시장 지도] = 브라우저 뒤로(같은 기록), 아니면(새로고침 · 공유 링크) 주소를 바꿔 지도로. */
  let pushed = false;
  let mounted = false;
  /** 돌고 있는 전환 — 방향을 바꾸면(중간에 뒤로) 같은 애니메이션들을 거꾸로 돌린다. */
  interface Run {
    dir: 'open' | 'close';
    anims: Animation[];
    ghost: HTMLElement | null;
  }
  let run: Run | null = null;

  /** 같은 경로 · 지금 쿼리에서 `?focus=` 만 바꾼 주소(라우터가 시장 `?m=` 등을 다시 붙인다). */
  function focusHref(f: { market: AtlasMarket; code: string } | null): string {
    const params = new URLSearchParams(location.search);
    if (f) params.set('focus', mapFocusValue(f.market, f.code));
    else params.delete('focus');
    const qs = params.toString();
    return `${location.pathname}${qs ? `?${qs}` : ''}`;
  }

  const canAnimate = () => typeof document !== 'undefined' && !document.hidden && typeof document.body.animate === 'function';

  $effect(() => {
    void focusKey;
    untrack(() => sync(focus));
  });

  function sync(f: MapFocus | null): void {
    const first = !mounted;
    mounted = true;
    if (f) {
      const m = f.market ?? atlasSelection.market;
      // 관계망 시장 = 지도 시장(브리핑 시장도 따라온다 — 돌아갈 원이 같은 지도에 있게).
      if (m !== atlasSelection.market) atlasSelection.market = m;
      if (f.code) atlasSelection.code = f.code;
      const was = shown;
      shown = { market: m, code: f.code };
      if (!was) void open(first);
      else if (run?.dir === 'close') turn('open');
      // 닫기가 막 시작돼 아직 애니메이션이 없으면(같은 틈에 앞으로 가기) — 닫기를 거둔다(close 가 다시 접는다).
      else if (leaving && !run) leaving = false;
      return;
    }
    if (!shown) return;
    if (run?.dir === 'open') turn('close');
    else if (!run) void close();
  }

  /** 지도 → 관계망. `first` = 이 탭을 그 주소로 막 열었음(새로고침 · 공유 링크 · 다른 화면) — 전환 없이. */
  async function open(first: boolean): Promise<void> {
    const target = shown;
    if (!target) return;
    mapFocus.active = true;
    leaving = false;
    // 이 탭이 열려 있는 동안 바뀐 주소 = 지도 기록 위에 쌓인 것(누름 · 다른 화면의 [관계망에서 보기] · 앞으로 가기) — 그러면 [← 시장 지도] = 뒤로.
    pushed = !first;
    const from = mapFocus.take(target.market, target.code);
    const kind = morphPlan({ animate: !first && canAnimate(), reduced: reducedMotion(), from: null, to: null }).kind;
    if (kind === 'instant') {
      bloomAt = null;
      folded = true;
      return;
    }
    bloomAt = kind === 'morph' ? performance.now() + (from ? MOTION.move : MOTION.chromeDelay) : null;
    await tick();
    // 그 틈에 닫혔거나(뒤로) 닫기가 시작됐으면 그쪽이 맡는다. 중심만 바뀐 것(옛 주소의 빈 중심을 정함)은 그대로 연다.
    if (!shown || leaving || !mapEl || !netEl) return;
    const r: Run = { dir: 'open', anims: [], ghost: null };
    run = r;
    const add = (a: Animation | null) => a && r.anims.push(a);
    if (kind === 'fade') {
      // 모션 줄이기 — 움직임 없이 교차 페이드.
      add(fx(mapEl, [{ opacity: 1 }, { opacity: 0 }], { duration: MOTION.reduce, easing: 'linear', fill: 'both' }));
      add(fx(netEl, [{ opacity: 0 }, { opacity: 1 }], { duration: MOTION.reduce, easing: 'linear', fill: 'both' }));
    } else {
      const dot = netEl.querySelector('[data-fx="center-dot"]');
      const to: Mark | null = dot ? markOf(dot) : null;
      const plan = morphPlan({ animate: true, reduced: false, from: from?.box ?? null, to: to?.box ?? null });
      const flight = plan.kind === 'morph' && plan.flight;
      // ② 나머지 지도는 제자리에서 흐려진다.
      add(fx(mapEl, [{ opacity: 1 }, { opacity: 0 }], { duration: MOTION.fade, easing: EASE.out, fill: 'both' }));
      if (flight && from && to && dot) {
        // ① 누른 원 → 가운데 노드(대역). 진짜 노드는 대역이 내려앉을 때까지 감춘다.
        const g = mountGhost(from, to);
        if (g) {
          r.ghost = g.el;
          g.anims.forEach(add);
          add(fx(dot, [{ opacity: 0 }, { opacity: 0 }], { duration: MOTION.move, fill: 'both' }));
        }
      } else if (dot) {
        // 그림에 없는 종목 — 가운데 노드가 제자리에서 나타난다(0.9 → 1, 투명도).
        add(fx(dot, [{ transform: `scale(${MOTION.from})`, opacity: 0 }, { transform: 'none', opacity: 1 }], { duration: MOTION.chrome, easing: EASE.out, fill: 'both' }));
      }
      // 머리 · 범례 · 목록 틀 · 가운데 이름은 투명도만(대역이 반쯤 왔을 때부터).
      for (const el of netEl.querySelectorAll('[data-fx="chrome"]')) {
        add(fx(el, [{ opacity: 0 }, { opacity: 1 }], { duration: MOTION.chrome, delay: flight ? MOTION.chromeDelay : 0, easing: EASE.out, fill: 'both' }));
      }
    }
    await finish(r);
  }

  /** 관계망 → 지도. 가운데 노드가 그 종목 원 자리로 돌아가고(지도 그림에 있으면) 지도가 다시 나타난다. */
  async function close(): Promise<void> {
    const target = shown;
    if (!target) return;
    leaving = true;
    const dot = netEl?.querySelector('[data-fx="center-dot"]') ?? null;
    const from: Mark | null = dot ? markOf(dot) : null;
    const kind = morphPlan({ animate: canAnimate() && !!netEl, reduced: reducedMotion(), from: null, to: null }).kind;
    folded = false;
    await tick();
    if (shown === null) return;
    if (!leaving) {
      // 그 틈에 다시 열렸다(앞으로 가기) — 접고 관계망 그대로.
      folded = true;
      return;
    }
    if (kind === 'instant' || !mapEl || !netEl) {
      done();
      return;
    }
    const r: Run = { dir: 'close', anims: [], ghost: null };
    run = r;
    const add = (a: Animation | null) => a && r.anims.push(a);
    if (kind === 'fade') {
      add(fx(netEl, [{ opacity: 1 }, { opacity: 0 }], { duration: MOTION.reduce, easing: 'linear', fill: 'both' }));
      add(fx(mapEl, [{ opacity: 0 }, { opacity: 1 }], { duration: MOTION.reduce, easing: 'linear', fill: 'both' }));
    } else {
      // 돌아갈 원 — 지도 그림에 그 종목이 있으면 그 자리(그 종목을 고른 채로).
      const to = target.code ? (mapFocus.locate?.(target.market, target.code, true) ?? null) : null;
      add(fx(netEl, [{ opacity: 1 }, { opacity: 0 }], { duration: MOTION.out, easing: EASE.out, fill: 'both' }));
      add(fx(mapEl, [{ opacity: 0 }, { opacity: 1 }], { duration: MOTION.fade, delay: MOTION.backDelay, easing: EASE.out, fill: 'both' }));
      if (from && to) {
        const g = mountGhost(from, to);
        if (g) {
          r.ghost = g.el;
          g.anims.forEach(add);
        }
      }
    }
    await finish(r);
  }

  /** 중간에 방향을 바꾼다 — 돌고 있는 애니메이션(대역 · 지도 · 머리 · 이웃 퍼짐)을 그 자리에서 거꾸로. */
  function turn(dir: 'open' | 'close'): void {
    if (!run || run.dir === dir) return;
    run.dir = dir;
    leaving = dir === 'close';
    if (dir === 'close') folded = false;
    for (const a of new Set([...run.anims, ...fxAnimations(netEl)])) a.reverse();
  }

  /** 전환이 (거꾸로 돌았어도) 다 끝나면 그때 방향으로 마무리. */
  async function finish(r: Run): Promise<void> {
    while (r.anims.some((a) => a.playState === 'running' || a.playState === 'paused')) {
      await Promise.all(r.anims.map((a) => a.finished.catch(() => undefined)));
    }
    if (run !== r) return;
    run = null;
    r.ghost?.remove();
    if (r.dir === 'open') {
      // 지도를 접으면 문서가 짧아진다 — 지금 스크롤이 남게(브라우저가 스크롤을 당기면 관계망이 통째로 튄다) 관계망 칸을 화면 아래까지 늘린다.
      if (netEl) {
        const top = netEl.getBoundingClientRect().top + window.scrollY;
        const need = window.scrollY + window.innerHeight - top;
        if (need > netEl.offsetHeight) netEl.style.minHeight = `${Math.ceil(need)}px`;
      }
      folded = true;
      await tick();
      for (const a of r.anims) a.cancel();
      // 키보드 · 화면 읽기 — 관계망의 [← 시장 지도]로.
      netEl?.querySelector<HTMLElement>('[data-fx="back"]')?.focus({ preventScroll: true });
    } else {
      const inside = netEl?.contains(document.activeElement) ?? false;
      done();
      await tick();
      for (const a of r.anims) a.cancel();
      if (inside) mapEl?.querySelector<HTMLElement>('canvas, [tabindex]')?.focus({ preventScroll: true });
    }
  }

  function done(): void {
    pushed = false;
    shown = null;
    folded = false;
    leaving = false;
    bloomAt = null;
    mapFocus.active = false;
  }

  // 지도 보기가 종목 누름을 넘긴다(흐름 지도 종목 원 · 상세 [관계망에서 보기]) — 기록을 쌓아 연다(뒤로 = 지도).
  $effect(() => {
    const openFrom = (m: AtlasMarket, code: string, from: Mark | null) => {
      if (shown || run) return;
      mapFocus.press(m, code, from);
      router.navigate(focusHref({ market: m, code }));
    };
    mapFocus.open = openFrom;
    return () => {
      if (mapFocus.open === openFrom) mapFocus.open = null;
      mapFocus.active = false;
      run?.ghost?.remove();
    };
  });

  /** [← 시장 지도] · Esc. 지도 기록 위에 쌓인 관계망이면 브라우저 뒤로와 같다(기록이 쌓이지 않게). */
  function back(): void {
    if (!shown || leaving) return;
    if (pushed) history.back();
    else router.navigate(focusHref(null), true);
  }

  /** 관계망 안 중심 이동 — 주소를 바꾼다(기록은 쌓지 않는다 — 뒤로 = 지도, 지나온 길은 관계망 위 줄). */
  function recenter(m: AtlasMarket, code: string): void {
    if (leaving) return;
    if (m !== atlasSelection.market) atlasSelection.market = m;
    atlasSelection.code = code;
    shown = { market: m, code };
    router.navigate(focusHref({ market: m, code }), true);
  }

  // 브리핑 머리에서 시장을 바꾸면(관계망과 다른 시장) 관계망을 닫고 그 시장 지도로.
  let lastDriven = untrack(() => driven);
  $effect(() => {
    const d = driven;
    untrack(() => {
      if (d === lastDriven) return;
      lastDriven = d;
      if (d !== undefined && shown && shown.market !== d && !leaving) router.navigate(focusHref(null), true);
    });
  });

  function onKey(e: KeyboardEvent): void {
    if (e.key !== 'Escape' || !shown || leaving || e.defaultPrevented || overlays.top) return;
    const t = e.target as HTMLElement | null;
    if (t?.closest('input, textarea, select, [role=dialog]')) return;
    e.preventDefault();
    back();
  }
</script>

<svelte:window onkeydown={onKey} />

{#snippet controls()}
  {#if driven === undefined}<Segmented label="시장" options={MARKETS} value={market} onchange={(m) => (atlasSelection.market = m)} />{/if}
  <Segmented label="지도 보기" options={MAP_VIEWS} value={view} onchange={(v) => pick(v as MapView)} />
{/snippet}

<div class="stack">
  <div class="layer" class:folded bind:this={mapEl} inert={shown !== null && !leaving}>
    {#if view === 'map' && !(gState.env?.data && gState.env.data.market === market)}
      <div class="views">{@render controls()}</div>
    {/if}

    {#if view === 'flow'}
      <FlowMap {controls} />
    {:else if gState.env?.data && gState.env.data.market === market}
      <TreemapView doc={gState.env.data} intraday={iState.env?.data ?? null} {controls} />
    {:else if gState.kind === 'error'}
      <ErrorState error={gState.error} retryAt={gState.retryAt} pending={false} />
    {:else}
      <SkLines lines={8} />
    {/if}
  </div>

  {#if shown}
    <div class="layer net" bind:this={netEl} inert={leaving}>
      <RelationFocus market={shown.market} code={shown.code} {bloomAt} {leaving} onback={back} onrecenter={recenter} />
    </div>
  {/if}
</div>

<style>
  .views {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px 18px;
    padding: 12px 0 10px;
  }

  /* 지도와 관계망을 한 칸에 겹친다 — 전환 동안 둘 다 보이고(관계망이 위), 자리 잡으면 지도를 접는다. */
  .stack {
    display: grid;
    min-width: 0;
  }

  .layer {
    grid-area: 1 / 1;
    min-width: 0;
  }

  .layer.net {
    z-index: 1;
    align-self: start;
  }

  /* 접힌 지도 — 높이 0 · 숨김. 폭과 안쪽 크기(캔버스 · 고정 높이 칸)는 그대로라 돌아갈 원 자리가 변하지 않는다. */
  .layer.folded {
    height: 0;
    overflow: hidden;
    visibility: hidden;
  }
</style>
