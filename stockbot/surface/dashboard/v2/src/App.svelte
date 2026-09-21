<script lang="ts">
  import { onMount } from 'svelte';
  import Header from './lib/Header.svelte';
  import MapCanvas from './lib/MapCanvas.svelte';
  import SearchBox from './lib/SearchBox.svelte';
  import SidePanel from './lib/SidePanel.svelte';
  import { fetchBadgeSets, fetchMarketMap, fetchStockRelations, MAP_URL, type RelationKind } from './lib/api';
  import { buildLayout, type MapLayout } from './lib/layout';
  import { EMPTY_SEARCH, runSearch, type SearchResult } from './lib/search';
  import type { BadgeState, MarketMap } from './lib/types';

  const SEARCH_DEBOUNCE_MS = 120;

  // map·layout 은 불변 스냅샷이라 깊은 프록시가 필요 없다(8,897 노드를 프록시하면 검색 1회마다
  // 수천 개 의존이 등록된다) — $state.raw 로 참조 교체만 추적한다.
  let map = $state.raw<MarketMap | null>(null);
  let source = $state<'api' | 'fixture'>('api');
  let layout = $state.raw<MapLayout | null>(null);
  let loadError = $state<string | null>(null);
  let badges = $state<BadgeState>({ status: 'loading' });
  let selected = $state<number | null>(null);
  let query = $state('');
  let debouncedQuery = $state('');
  let fps = $state(0);
  let reduceMotion = $state(false);
  let mapRef = $state<ReturnType<typeof MapCanvas> | undefined>(undefined);
  type RelationHighlight = { index: number; kind: RelationKind };
  let relationHighlights = $state.raw<RelationHighlight[]>([]);
  let relationRequest = 0;

  let debounceTimer = 0;

  const search = $derived<SearchResult>(
    layout && map ? runSearch(layout, map.nodes, debouncedQuery) : EMPTY_SEARCH,
  );
  const selectedNode = $derived(map && selected !== null ? (map.nodes[selected] ?? null) : null);

  function onQueryInput(v: string): void {
    query = v;
    clearTimeout(debounceTimer);
    debounceTimer = window.setTimeout(() => {
      debouncedQuery = v;
    }, SEARCH_DEBOUNCE_MS);
  }

  function pickResult(index: number): void {
    selected = index;
    mapRef?.flyToNode(index);
  }

  function relationFitIndices(): number[] {
    const out = new Set<number>();
    if (selected !== null) out.add(selected);
    for (const row of relationHighlights) out.add(row.index);
    return [...out];
  }

  $effect(() => {
    const current = selectedNode;
    const currentMap = map;
    if (!current || !currentMap) {
      relationHighlights = [];
      relationRequest += 1;
      return;
    }
    const request = ++relationRequest;
    relationHighlights = [];
    void fetchStockRelations(current.symbol, current.analysis_market)
      .then((data) => {
        if (request !== relationRequest || !map) return;
        const bySymbol = new Map<string, number>();
        map.nodes.forEach((row, index) => bySymbol.set(row.symbol.toUpperCase(), index));
        const out: RelationHighlight[] = [];
        const seen = new Set<string>();
        const add = (symbol: string | undefined, kind: RelationKind): void => {
          const key = String(symbol || '').trim().toUpperCase();
          if (!key || key === current.symbol.toUpperCase()) return;
          const index = bySymbol.get(key);
          if (index === undefined) return;
          const dedupe = kind + ':' + index;
          if (seen.has(dedupe)) return;
          seen.add(dedupe);
          out.push({ index, kind });
        };
        // KR HEALTHY sector peers are already drawn directly from map layout.
        // US / weak-map sector classification uses the verified server fallback.
        if (current.sector_quality !== 'HEALTHY') {
          for (const peer of data.sector?.peers ?? []) add(peer.symbol, 'sector');
        }
        for (const peer of data.ownership?.peers ?? []) add(peer.symbol, 'ownership');
        for (const peer of data.news?.peers ?? []) add(peer.symbol, 'news');
        for (const membership of data.etf?.memberships ?? []) {
          for (const peer of membership.peers ?? []) add(peer.symbol, 'etf');
        }
        relationHighlights = out.slice(0, 24);
      })
      .catch(() => {
        if (request === relationRequest) relationHighlights = [];
      });
    return () => {
      if (request === relationRequest) relationRequest += 1;
    };
  });

  onMount(() => {
    const mq = window.matchMedia('(prefers-reduced-motion: reduce)');
    reduceMotion = mq.matches;
    const onMq = (e: MediaQueryListEvent) => (reduceMotion = e.matches);
    mq.addEventListener('change', onMq);

    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') selected = null;
    };
    window.addEventListener('keydown', onKey);

    void (async () => {
      try {
        const res = await fetchMarketMap();
        map = res.map;
        source = res.source;
        const built = buildLayout(res.map);
        layout = built;
        try {
          const requested = new URLSearchParams(window.location.search).get('symbol')?.trim().toUpperCase();
          if (requested) {
            const idx = res.map.nodes.findIndex((row) => row.symbol.toUpperCase() === requested);
            if (idx >= 0) {
              selected = idx;
              window.setTimeout(() => mapRef?.flyToNode(idx), 0);
            }
          }
        } catch {
          // URL query is optional. The map remains fully usable without it.
        }
        // 대표님이 직접 확인할 수 있게 콘솔에 실측값을 남긴다.
        console.info(
          `[market-map] layout ${built.ms.toFixed(1)}ms · nodes ${built.n} · sectors ${built.sectors.length} · source ${res.source}`,
        );
      } catch (err) {
        loadError = err instanceof Error ? err.message : String(err);
        console.error('[market-map] 적재 실패', err);
      }
    })();

    void (async () => {
      try {
        badges = { status: 'ok', sets: await fetchBadgeSets() };
      } catch (err) {
        badges = { status: 'error', reason: err instanceof Error ? err.message : String(err) };
      }
    })();

    return () => {
      mq.removeEventListener('change', onMq);
      window.removeEventListener('keydown', onKey);
      clearTimeout(debounceTimer);
    };
  });
</script>

<main>
  {#if loadError}
    <div class="fatal glass" role="alert">
      <h1>시장 지도를 불러오지 못했다</h1>
      <p class="reason">{loadError}</p>
      <p class="hint">
        요청 경로: <code>{MAP_URL}</code> — 대시보드 프로세스가 이 라우트를 갖고 있는지 확인이 필요하다.
      </p>
    </div>
  {:else if !map || !layout}
    <div class="loading">
      <span class="spin"></span>
      <p>전 상장 종목 적재 중…</p>
    </div>
  {:else}
    <MapCanvas
      bind:this={mapRef}
      {layout}
      nodes={map.nodes}
      matched={search.matched}
      {selected}
      {relationHighlights}
      {reduceMotion}
      onselect={(i) => (selected = i)}
      onfps={(v) => (fps = v)}
    />
    <Header
      {map}
      layoutMs={layout.ms}
      {fps}
      {source}
      onreset={() => {
        selected = null;
        mapRef?.resetView();
      }}
    />
    <SearchBox
      {layout}
      nodes={map.nodes}
      result={search}
      value={query}
      oninput={onQueryInput}
      onpick={pickResult}
    />
    <SidePanel
      {layout}
      nodes={map.nodes}
      node={selectedNode}
      nodeIndex={selected}
      {badges}
      asof={map.asof}
      {reduceMotion}
      onclose={() => (selected = null)}
      onzoom={() => {
        if (selected !== null) mapRef?.flyToNode(selected);
      }}
      onrelations={() => {
        mapRef?.flyToRelationNodes(relationFitIndices());
      }}
      onselect={(i) => {
        selected = i;
        mapRef?.flyToNode(i);
      }}
    />
    <p class="hint-bar">클릭 = 선택 · 섹터 클릭 = 확대 · 더블클릭 = 전체 · Esc = 패널 닫기 &nbsp;|&nbsp; 원 크기 = 시총(KR) · US·미수집 = 고정 소형 · "미분류" = 업종 미부여</p>
  {/if}
</main>

<style>
  main {
    position: absolute;
    inset: 0;
  }

  .loading {
    position: absolute;
    inset: 0;
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 14px;
    color: var(--text-2);
    font-size: 13px;
  }
  .spin {
    width: 26px;
    height: 26px;
    border-radius: 50%;
    border: 2px solid var(--line-1);
    border-top-color: var(--accent);
    animation: spin 780ms linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }

  .fatal {
    position: absolute;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    max-width: 620px;
    padding: 22px 26px;
    border-radius: 16px;
    border-color: color-mix(in srgb, var(--red) 40%, transparent);
  }
  .fatal h1 {
    margin: 0 0 10px;
    font-size: 17px;
    color: var(--red);
  }
  .reason {
    margin: 0 0 10px;
    font-size: 13px;
    color: var(--text-0);
    overflow-wrap: anywhere;
  }
  .hint {
    margin: 0;
    font-size: 12px;
    color: var(--text-3);
  }
  code {
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 11.5px;
    color: var(--text-1);
  }

  .hint-bar {
    position: absolute;
    left: 12px;
    bottom: 12px;
    margin: 0;
    z-index: 20;
    font-size: 11px;
    color: var(--text-3);
    background: rgba(10, 13, 19, 0.5);
    backdrop-filter: blur(8px);
    border: 1px solid var(--line-0);
    border-radius: 9px;
    padding: 5px 10px;
    pointer-events: none;
  }
</style>
