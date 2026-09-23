<script lang="ts">
  /**
   * 왼쪽 레일 — plan/UI.md §4.4. 페이지 7개 + 숫자키, 접으면 아이콘만(56px). 접어도 링크마다 접근 이름이 있다.
   * 아래쪽에 데이터 신선도(모양·색·글자로 구별 — 색만으로 구별하지 않음)와 표면 스냅샷 as-of. 누르면 주의 목록,
   * 사유는 마우스 올림과 키보드 포커스 모두에서 툴팁으로 보인다. 폰(≤760px)에서는 숨고 하단 탭 바가 대신한다.
   */
  import { desk } from '../data/client.svelte';
  import { ago, kstStamp } from '../format';
  import { PAGES, tabPath, defaultTab, type PageId } from '../nav';
  import { now } from '../now.svelte';
  import { router } from '../router.svelte';
  import { readString, writeString } from '../storage';
  import Skeleton from '../widgets/state/Skeleton.svelte';
  import { freshness } from './freshness';
  import { PAGE_ICON } from './icons';
  import { overlays } from './overlay.svelte';
  import { tip } from './tooltip.svelte';

  let { onprefetch }: { onprefetch: (page: PageId) => void } = $props();

  const stored = readString('railCollapsed');
  let collapsed = $state(stored === null ? window.matchMedia('(max-width: 1100px)').matches : stored === '1');

  const current = $derived(router.route.kind === 'page' ? router.route.page : null);
  const fresh = $derived(freshness(desk.safety, desk.ws));

  function toggle() {
    collapsed = !collapsed;
    writeString('railCollapsed', collapsed ? '1' : '0');
  }

  function pageHref(id: PageId): string {
    return id === 'analysis' ? '/analysis' : tabPath(id, defaultTab(id));
  }

  function go(event: MouseEvent, id: PageId) {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    router.gotoPage(id);
  }
</script>

<nav class="rail" class:collapsed aria-label="페이지">
  <ul class="pages">
    {#each PAGES as p (p.id)}
      <li>
        <a
          href={router.href(pageHref(p.id))}
          aria-current={current === p.id ? 'page' : undefined}
          aria-label="{p.label} (숫자키 {p.key})"
          aria-keyshortcuts={p.key}
          onclick={(e) => go(e, p.id)}
          onpointerenter={() => onprefetch(p.id)}
          onfocus={() => onprefetch(p.id)}
          use:tip={collapsed ? `${p.label} · ${p.key}` : null}
        >
          <svg viewBox="0 0 20 20" width="20" height="20" aria-hidden="true"><path d={PAGE_ICON[p.id]} /></svg>
          <span class="lbl">{p.label}</span>
          <kbd class="key" aria-hidden="true">{p.key}</kbd>
        </a>
      </li>
    {/each}
  </ul>

  <div class="foot">
    <button
      type="button"
      class="fresh"
      data-fresh={fresh.status}
      use:tip={fresh.detail}
      onclick={() => overlays.open('drawer', { type: 'caution', focus: 'all' })}
      aria-label="데이터 신선도 {fresh.label} — {fresh.detail}. 누르면 주의 목록"
    >
      <span class="mark" aria-hidden="true">{fresh.mark}</span>
      <!-- 두 줄 고정(상태 / as-of) — 확인 중에도 같은 높이라 레일 아래쪽이 움직이지 않는다(§4.6). -->
      <span class="fresh-text" aria-hidden="true">
        <span class="fresh-label">{fresh.label}</span>
        {#if fresh.asOf}
          <span class="asof tnum">스냅샷 {kstStamp(fresh.asOf, now.ms)} · {ago(fresh.asOf, now.ms)}</span>
        {:else if fresh.status !== 'unknown'}
          <span class="asof">스냅샷 as-of 없음</span>
        {:else}
          <span class="asof"><Skeleton width="120px" height="12px" /></span>
        {/if}
      </span>
    </button>
    <button type="button" class="collapse" onclick={toggle} aria-expanded={!collapsed} aria-label={collapsed ? '레일 펼치기' : '레일 접기'}>
      <svg viewBox="0 0 20 20" width="18" height="18" aria-hidden="true"><path d={collapsed ? 'M8 5l5 5-5 5' : 'M12 5 7 10l5 5'} /></svg>
      <span class="lbl">접기</span>
    </button>
  </div>
</nav>

<style>
  .rail {
    position: sticky;
    top: var(--masthead-h);
    height: calc(100dvh - var(--masthead-h));
    width: var(--rail-w);
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    gap: var(--sp-16);
    padding: 12px 8px;
    border-right: 1px solid var(--line);
    background: var(--bg);
    overflow-y: auto;
    overflow-x: hidden;
    z-index: var(--z-rail);
  }

  .collapsed {
    width: var(--rail-w-collapsed);
  }

  .pages {
    display: grid;
    gap: 2px;
  }

  a {
    position: relative;
    display: flex;
    align-items: center;
    gap: 12px;
    height: 40px;
    padding: 0 10px;
    border-radius: var(--r-panel);
    color: var(--ink2);
    white-space: nowrap;
    transition:
      background var(--dur-hover) var(--ease),
      color var(--dur-hover) var(--ease);
  }

  a:hover {
    background: var(--s1);
    color: var(--ink);
  }

  a[aria-current='page'] {
    background: var(--s2);
    color: var(--ink);
  }

  a[aria-current='page']::before {
    content: '';
    position: absolute;
    left: 0;
    top: 10px;
    bottom: 10px;
    width: 2px;
    border-radius: 2px;
    background: var(--accent);
  }

  svg {
    flex: none;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.6;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .lbl {
    flex: 1 1 auto;
    min-width: 0;
    font-size: var(--fs-15);
    overflow: hidden;
  }

  .key {
    flex: none;
  }

  .collapsed .lbl,
  .collapsed .key,
  .collapsed .fresh-text {
    display: none;
  }

  .foot {
    display: grid;
    gap: var(--sp-8);
  }

  .fresh {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    width: 100%;
    padding: 8px 10px;
    border-radius: var(--r-panel);
    min-height: 40px;
    text-align: left;
    color: inherit;
    transition: background var(--dur-hover) var(--ease);
  }

  .fresh:hover {
    background: var(--s1);
  }

  .collapsed .fresh {
    justify-content: center;
    align-items: center;
    padding: 8px 0;
  }

  /* 상태 = 모양(● 최신 · ▲ 기준 초과 · × 끊김 · ? 확인 중) + 색 — 접은 레일에서도 색 없이 구별된다. */
  .mark {
    flex: none;
    width: 12px;
    margin-top: 2px;
    font: 600 12px / 16px var(--f-sans);
    text-align: center;
    color: var(--ink3);
  }

  .collapsed .mark {
    margin-top: 0;
    font-size: 14px;
  }

  [data-fresh='live'] .mark {
    color: var(--live);
  }

  [data-fresh='stale'] .mark {
    color: var(--warn);
  }

  .fresh-text {
    display: grid;
    grid-template-rows: 20px 18px;
    gap: 2px;
    min-width: 0;
  }

  .fresh-label {
    font-size: var(--fs-13);
    line-height: 20px;
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  [data-fresh='stale'] .fresh-label {
    color: var(--warn);
  }

  .asof {
    font-size: var(--fs-12);
    line-height: 18px;
    color: var(--ink3);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .collapse {
    display: flex;
    align-items: center;
    gap: 12px;
    height: 36px;
    padding: 0 10px;
    border-radius: var(--r-panel);
    color: var(--ink3);
    transition: background var(--dur-hover) var(--ease);
  }

  .collapse:hover {
    background: var(--s1);
    color: var(--ink);
  }

  @media (max-width: 760px) {
    .rail {
      display: none;
    }
  }
</style>
