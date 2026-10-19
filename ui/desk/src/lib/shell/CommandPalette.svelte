<script lang="ts">
  /**
   * P-14 명령 팔레트 — `/` · `Ctrl K`. 결과 묶음: 종목(ui.symbol_search.v1, 서버 순서 그대로) · 페이지 · 최근 · 동작.
   * Enter = 종목분석 · Shift+Enter = 종목 퀵 드로어(P-01, 단계 3 자리표시) · ↑↓ · Esc.
   * 종목 사전(ui.symbol_dictionary.v1)은 Worker 에 캐시되고, 팔레트를 열 때 미리 받는다.
   * 쓰기 동작은 없다(관심 추가 등은 §22 운영 명령 어휘에 없음 — 운영 명령은 CommandBar·P-11).
   */
  import { onMount } from 'svelte';
  import type { SymbolRef } from '../data/contracts';
  import { desk, exposeLive, searchSymbols, warmDictionary } from '../data/client.svelte';
  import type { ExposedItem } from '../data/expose';
  import { currentError, describeError, type SearchOutcome } from '../data/protocol';
  import { kstStamp } from '../format';
  import { PAGES, analysisPath, tabPath } from '../nav';
  import { router } from '../router.svelte';
  import ErrorState from '../widgets/state/ErrorState.svelte';
  import LoadingNote from '../widgets/state/LoadingNote.svelte';
  import Skeleton from '../widgets/state/Skeleton.svelte';
  import { overlays, type OverlayEntry } from './overlay.svelte';
  import { THEME_LABEL, prefs } from './prefs.svelte';
  import { NOTIFY_LABEL, alertCentre } from './alerts.svelte';
  import { recent } from './recent.svelte';

  let { entry }: { entry: OverlayEntry } = $props();

  type Option = {
    id: string;
    group: 'symbol' | 'page' | 'recent' | 'action';
    label: string;
    sub: string;
    badge: string | null;
    run: (shift: boolean) => void;
  };

  const DEBOUNCE_MS = 80;
  const LIMIT = 20;

  let q = $state('');
  let outcome = $state.raw<SearchOutcome | null>(null);
  let searching = $state(false);
  let activeIndex = $state(0);
  let notice = $state<string | null>(null);
  let listEl = $state<HTMLDivElement | null>(null);
  let timer: ReturnType<typeof setTimeout> | null = null;
  let searchedFor = $state('');
  /** 지금 검색을 보낸 시각 — 1초 넘게 걸리면 "종목 찾는 중 · N초". */
  let searchSince = $state<number | null>(null);

  onMount(() => {
    warmDictionary();
    return () => {
      if (timer !== null) clearTimeout(timer);
    };
  });

  function runSearch(term: string) {
    searching = true;
    searchSince = Date.now();
    searchSymbols(term, LIMIT).then((result) => {
      if (result === null) return; // 더 새 검색이 시작됨
      if (term !== q.trim()) return; // 그사이 검색어가 바뀜 — 옛 결과를 새 검색어에 붙이지 않는다
      searchedFor = term;
      outcome = result;
      searching = false;
    });
  }

  // 검색어가 바뀌면 새 결과가 올 때까지 종목 항목을 비운다(Enter 가 옛 검색어의 결과를 열지 않게).
  $effect(() => {
    const term = q.trim();
    notice = null;
    activeIndex = 0;
    outcome = null;
    searching = term !== '';
    if (timer !== null) clearTimeout(timer);
    if (!term) return;
    timer = setTimeout(() => runSearch(term), DEBOUNCE_MS);
  });

  function close() {
    overlays.close(entry.id);
  }

  function openSymbol(ref: SymbolRef, shift: boolean) {
    if (!ref.analysis_market) {
      notice = `${ref.name ?? ref.code}: analysis_market 이 null 이라 종목 주소를 만들 수 없습니다(UI 는 시장을 추정하지 않음).`;
      return;
    }
    if (shift) {
      overlays.open('drawer', { type: 'symbol', market: ref.analysis_market, code: ref.code });
      return;
    }
    recent.addSymbol({ ...ref, analysis_market: ref.analysis_market });
    close();
    router.navigate(analysisPath(ref.analysis_market, ref.code));
  }

  function openPath(path: string, label: string) {
    recent.addPage(path, label);
    close();
    router.navigate(path);
  }

  const pageOptions = $derived.by((): Option[] => {
    const term = q.trim().toLowerCase();
    const out: Option[] = [];
    for (const p of PAGES) {
      const pagePath = p.id === 'analysis' ? '/analysis' : tabPath(p.id, p.tabs[0].id);
      const pageHit = !term || p.label.toLowerCase().includes(term) || p.id.includes(term);
      if (pageHit) {
        out.push({
          id: `page-${p.id}`,
          group: 'page',
          label: p.label,
          sub: p.tabs.map((t) => t.label).join(' · '),
          badge: p.key,
          run: () => openPath(pagePath, p.label),
        });
      }
      if (!term || p.id === 'analysis') continue;
      for (const t of p.tabs) {
        if (t.label.toLowerCase().includes(term) || t.id.includes(term)) {
          const path = tabPath(p.id, t.id);
          out.push({
            id: `tab-${p.id}-${t.id}`,
            group: 'page',
            label: `${p.label} › ${t.label}`,
            sub: path,
            badge: null,
            run: () => openPath(path, `${p.label} › ${t.label}`),
          });
        }
      }
    }
    return out;
  });

  // ⑩ 보이는 종목을 수집기가 오늘 1분봉으로 받게 알린다(정민님 결정 2026-10-13 — 수요 알림만, 판정·주문과 무관). 검색 상위 결과.
  $effect(() => {
    if (!q.trim() || outcome?.kind !== 'ready' || searchedFor !== q.trim()) return;
    const items = outcome.env.data.results.flatMap((r): ExposedItem[] => {
      // 국장·미장 분석 시장만(그 밖은 수집 대상 아님) — 지역 상수로 좁혀 'KR' | 'US' 로 싣는다.
      const market = r.analysis_market;
      return market === 'KR' || market === 'US' ? [{ market, symbol: r.code }] : [];
    });
    return exposeLive('SEARCH', items);
  });

  const symbolOptions = $derived.by((): Option[] => {
    if (!q.trim() || outcome?.kind !== 'ready' || searchedFor !== q.trim()) return [];
    return outcome.env.data.results.map((r, i) => ({
      id: `sym-${i}-${r.code}`,
      group: 'symbol' as const,
      label: r.name ?? r.code,
      sub: r.code,
      badge: r.market ?? r.analysis_market,
      run: (shift: boolean) => openSymbol(r, shift),
    }));
  });

  const recentOptions = $derived.by((): Option[] => {
    if (q.trim()) return [];
    return recent.items.map((item) =>
      item.kind === 'symbol'
        ? {
            id: `recent-sym-${item.analysis_market}-${item.code}`,
            group: 'recent' as const,
            label: item.name ?? item.code,
            sub: item.code,
            badge: item.market ?? item.analysis_market,
            run: (shift: boolean) =>
              openSymbol({ code: item.code, name: item.name, market: item.market, analysis_market: item.analysis_market }, shift),
          }
        : {
            id: `recent-page-${item.path}`,
            group: 'recent' as const,
            label: item.label,
            sub: item.path,
            badge: null,
            run: () => openPath(item.path, item.label),
          },
    );
  });

  const actionOptions = $derived.by((): Option[] => {
    const term = q.trim();
    const all: Option[] = [
      {
        id: 'act-theme',
        group: 'action',
        label: `테마 전환 — 지금 ${THEME_LABEL[prefs.theme]}`,
        sub: '다크 → 라이트 → 시스템 (이 브라우저만)',
        badge: null,
        run: () => prefs.cycleTheme(),
      },
      {
        id: 'act-motion',
        group: 'action',
        label: prefs.reduceMotion ? '모션 줄이기 끄기' : '모션 줄이기 켜기',
        sub: '테이프·맥박·점멸·스플래시 연출을 한 번에 가라앉힘 (이 브라우저만)',
        badge: null,
        run: () => prefs.toggleMotion(),
      },
      {
        id: 'act-alert-notify',
        group: 'action',
        label: alertCentre.notify === 'on' ? '알림 센터 브라우저 알림 끄기' : '알림 센터 브라우저 알림 켜기',
        sub: `탭이 숨어 있을 때 보유 보호 · 보유 사건 — 지금 ${NOTIFY_LABEL[alertCentre.notify]} (이 브라우저만)`,
        badge: null,
        run: () => void alertCentre.toggleNotify(),
      },
    ];
    if (!term) return all;
    return all.filter((o) => o.label.includes(term) || o.sub.includes(term));
  });

  const groups = $derived(
    [
      { id: 'symbol', label: '종목', options: symbolOptions },
      { id: 'recent', label: '최근', options: recentOptions },
      { id: 'page', label: '페이지', options: pageOptions },
      { id: 'action', label: '동작', options: actionOptions },
    ].filter((g) => g.options.length > 0),
  );

  const flat = $derived(groups.flatMap((g) => g.options));
  const active = $derived(flat[Math.min(activeIndex, flat.length - 1)] ?? null);

  $effect(() => {
    const id = active?.id;
    if (!id || !listEl) return;
    listEl.querySelector(`[id="${CSS.escape(id)}"]`)?.scrollIntoView({ block: 'nearest' });
  });

  function onKey(event: KeyboardEvent) {
    if (event.isComposing || event.keyCode === 229) return; // 한글 조합 중에는 선택하지 않는다
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      if (flat.length) activeIndex = (activeIndex + 1) % flat.length;
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      if (flat.length) activeIndex = (activeIndex - 1 + flat.length) % flat.length;
    } else if (event.key === 'Home' && event.ctrlKey) {
      event.preventDefault();
      activeIndex = 0;
    } else if (event.key === 'End' && event.ctrlKey) {
      event.preventDefault();
      activeIndex = Math.max(0, flat.length - 1);
    } else if (event.key === 'Enter') {
      event.preventDefault();
      active?.run(event.shiftKey);
    }
  }

  const dict = $derived(desk.dictionary);
  /** 재시도 중(loading)에도 직전 실패를 보인다. */
  const dictError = $derived(currentError(dict));
</script>

<div class="palette">
  <!-- 캡슐과 같은 높이·같은 돋보기 자리: 펼치는 첫 프레임이 캡슐과 겹친다. 빈 입력에서는 돋보기가 입력 커서로 모핑한다. -->
  <div class="field">
    <svg class="glass" class:caret={q === ''} viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
      <g class="lens"><circle cx="7" cy="7" r="4.6" /></g>
      <line class="handle" x1="10.4" y1="10.4" x2="13.8" y2="13.8" />
    </svg>
    <input
      id="palette-input"
      type="text"
      role="combobox"
      aria-expanded="true"
      aria-controls="palette-list"
      aria-autocomplete="list"
      aria-activedescendant={active?.id}
      aria-label="종목·페이지 검색"
      placeholder="종목·페이지 검색 — 종목명·코드·초성·티커"
      autocomplete="off"
      spellcheck="false"
      class:hide-caret={q === ''}
      bind:value={q}
      onkeydown={onKey}
    />
    <kbd>Esc</kbd>
  </div>

  <div class="list" id="palette-list" role="listbox" aria-label="검색 결과" bind:this={listEl}>
    {#if q.trim()}
      <div class="status">
        {#if searching}
          <!-- 로딩 골격 = 결과 행과 같은 높이(§4.6) -->
          <div class="sk-rows" aria-label="검색 중">
            <LoadingNote label="종목" verb="찾는 중" since={searchSince} overlay />
            {#each [34, 26, 30] as w (w)}
              <div class="sk-opt"><Skeleton width="{w}%" height="14px" /><Skeleton width="72px" height="12px" /></div>
            {/each}
          </div>
        {:else if outcome?.kind === 'error'}
          <ErrorState error={outcome.error} onretry={() => runSearch(q.trim())} />
        {:else if outcome?.kind === 'ready' && outcome.env.data.results.length === 0}
          <p class="empty">
            종목 결과 0건 · {outcome.env.data.blank_reason ?? `‘${searchedFor}’와 일치하는 종목 없음`}
            {#if outcome.env.data.universe_count !== null}<span class="dim">{' · '}유니버스 {outcome.env.data.universe_count.toLocaleString('ko-KR')}종목</span>{/if}
          </p>
        {/if}
      </div>
    {/if}

    {#each groups as g (g.id)}
      <div class="group" role="group" aria-labelledby="pg-{g.id}">
        <div class="glabel" id="pg-{g.id}">{g.label}</div>
        {#each g.options as o (o.id)}
          <div
            class="opt"
            id={o.id}
            role="option"
            tabindex="-1"
            aria-selected={active?.id === o.id}
            onpointermove={() => (activeIndex = flat.indexOf(o))}
            onclick={(e) => o.run(e.shiftKey)}
            onkeydown={(e) => {
              if (e.key === 'Enter') o.run(e.shiftKey);
            }}
          >
            <span class="o-label">{o.label}</span>
            <!-- 코드·주소만 고정폭, 페이지 질문·동작 설명은 본문 서체 -->
            <span class="o-sub" class:mono={!(o.id.startsWith('page-') || o.group === 'action')}>{o.sub}</span>
            {#if o.badge}<span class="o-badge mono">{o.badge}</span>{/if}
          </div>
        {/each}
      </div>
    {/each}
  </div>

  {#if notice}
    <p class="notice" role="alert">{notice}</p>
  {/if}

  <footer class="foot">
    <span class="keys"><kbd>↑</kbd><kbd>↓</kbd> 이동 · <kbd>Enter</kbd> 종목분석 · <kbd>Shift Enter</kbd> 퀵 드로어 · <kbd>Esc</kbd> 닫기</span>
    <span class="dict">
      {#if dict.env}
        종목 사전 {dict.env.count.toLocaleString('ko-KR')}종목 · {kstStamp(dict.env.generated_at)}
      {:else if dictError}
        종목 사전 없음 — {describeError(dictError)}{dict.kind === 'loading' ? ' · 다시 받는 중' : ''}
      {:else}
        종목 사전 받는 중
      {/if}
    </span>
  </footer>
</div>

<style>
  .palette {
    display: grid;
    grid-template-rows: auto minmax(0, 1fr) auto auto;
    max-height: min(72vh, 640px);
    min-height: 0;
  }

  .field {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 44px;
    padding: 0 8px 0 12px;
    border-bottom: 1px solid var(--line);
    color: var(--ink2);
  }

  /* 돋보기 ↔ 입력 커서 모핑(RW-MORPH-SEARCH): 렌즈 원이 세로로 눌려 커서가 되고 손잡이는 렌즈로 접힌다. transform·opacity 만. */
  .glass {
    flex: none;
    overflow: visible;
  }

  .glass circle,
  .glass line {
    fill: none;
    stroke: currentColor;
    stroke-width: 1.5;
    stroke-linecap: round;
  }

  .lens {
    transform-box: view-box;
    transform-origin: 7px 7px;
    transition: transform 240ms var(--ease);
  }

  .handle {
    transform-box: view-box;
    transform-origin: 10.4px 10.4px;
    transition:
      transform 240ms var(--ease),
      opacity 160ms linear;
  }

  .glass.caret {
    color: var(--ink);
  }

  .glass.caret .lens {
    transform: scale(0.08, 1.35);
    animation: caret-blink 1s steps(1, end) 350ms infinite;
  }

  .glass.caret .handle {
    transform: scale(0);
    opacity: 0;
  }

  @keyframes caret-blink {
    50% {
      opacity: 0;
    }
  }

  input {
    flex: 1 1 auto;
    min-width: 0;
    height: 42px;
    border: 0;
    outline: none;
    background: transparent;
    font-size: var(--fs-15);
    color: var(--ink);
  }

  input.hide-caret {
    caret-color: transparent;
  }

  input::placeholder {
    color: var(--ink3);
  }

  .list {
    overflow-y: auto;
    overscroll-behavior: contain;
    padding: 8px;
    min-height: 120px;
  }

  .status {
    padding: 4px 8px;
  }

  .status:empty {
    display: none;
  }

  .sk-rows {
    position: relative;
    display: grid;
    margin: 0 -8px;
  }

  .sk-opt {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: var(--row-h);
    padding: 8px 10px;
  }

  .empty {
    font-size: var(--fs-14);
    color: var(--ink2);
    padding: 4px 0 8px;
  }

  .dim {
    color: var(--ink3);
  }

  .group + .group {
    margin-top: 8px;
  }

  .glabel {
    padding: 10px 12px 4px;
    font-size: 11.5px;
    color: var(--ink3);
  }

  .opt {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 36px;
    padding: 0 12px;
    border-radius: var(--r-ctl);
    cursor: pointer;
  }

  .opt:hover {
    background: var(--s2);
  }

  .opt[aria-selected='true'] {
    background: var(--s3);
  }

  .o-label {
    flex: 0 1 auto;
    min-width: 0;
    font-size: var(--fs-body);
    color: var(--ink);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .o-sub {
    flex: 1 1 auto;
    min-width: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .o-sub.mono {
    font-size: var(--fs-12);
  }

  .o-badge {
    flex: none;
    font: 400 10.5px / 16px var(--f-mono);
    color: var(--ink3);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    padding: 0 5px;
  }

  .notice {
    margin: 0 16px 8px;
    padding: 8px 12px;
    border-radius: var(--r-chip);
    background: var(--s2);
    color: var(--ink);
    font-size: var(--fs-14);
  }

  .foot {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: 4px 16px;
    padding: 8px 12px;
    border-top: 1px solid var(--line);
    font-size: 11.5px;
    color: var(--ink3);
  }

  .keys {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px;
  }

  @media (max-width: 760px) {
    .palette {
      max-height: calc(100dvh - var(--panel-top, 0px) - 10px);
    }

    .keys {
      display: none;
    }
  }
</style>
