<script lang="ts">
  /** 폰 "더보기" 시트 — 계좌 · 시스템 · 지도·자료실, 검색, 데이터 신선도, 화면 설정. */
  import { desk } from '../../data/client.svelte';
  import { ago, kstStamp } from '../../format';
  import { defaultTab, pageDef, tabPath, type PageId } from '../../nav';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import Drawer from '../Drawer.svelte';
  import { freshness } from '../freshness';
  import { PAGE_ICON } from '../icons';
  import { overlays, type OverlayEntry } from '../overlay.svelte';
  import { THEME_LABEL, prefs } from '../prefs.svelte';

  let { entry }: { entry: OverlayEntry } = $props();

  const MORE: PageId[] = ['account', 'system', 'atlas'];
  const fresh = $derived(freshness(desk.safety, desk.ws));

  function go(id: PageId) {
    overlays.close(entry.id, false);
    router.gotoPage(id);
  }
</script>

<Drawer {entry} title="더보기">
  <ul class="pages">
    {#each MORE as id (id)}
      <li>
        <a
          href={router.href(tabPath(id, defaultTab(id)))}
          onclick={(e) => {
            e.preventDefault();
            go(id);
          }}
        >
          <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true"><path d={PAGE_ICON[id]} /></svg>
          <span>{pageDef(id).label}</span>
          <span class="q">{pageDef(id).tabs.map((t) => t.label).join(' · ')}</span>
        </a>
      </li>
    {/each}
  </ul>

  <div class="rows">
    <button type="button" class="row" onclick={() => overlays.open('modal', { type: 'palette' })}>종목·페이지 검색</button>
    <button type="button" class="row" onclick={() => prefs.cycleTheme()}>테마 — {THEME_LABEL[prefs.theme]}</button>
    <button type="button" class="row" onclick={() => prefs.toggleMotion()}>모션 줄이기 — {prefs.reduceMotion ? '켜짐' : '꺼짐'}</button>
  </div>

  <p class="fresh" data-fresh={fresh.status}>
    <span class="dot" aria-hidden="true"></span>
    데이터 {fresh.label}
    {#if fresh.asOf}· 스냅샷 {kstStamp(fresh.asOf, now.ms)} ({ago(fresh.asOf, now.ms)}){/if}
  </p>
</Drawer>

<style>
  .pages {
    display: grid;
    border-top: 1px solid var(--line);
  }

  .pages a {
    display: grid;
    grid-template-columns: 24px minmax(0, 1fr);
    align-items: center;
    gap: 2px 12px;
    padding: 12px 4px;
    border-bottom: 1px solid var(--line);
  }

  .pages svg {
    grid-row: span 2;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.6;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .q {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .rows {
    display: grid;
    margin-top: 16px;
    border-top: 1px solid var(--line);
  }

  .row {
    text-align: left;
    padding: 12px 4px;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-15);
  }

  .fresh {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 16px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--ink3);
  }

  [data-fresh='live'] .dot {
    background: var(--live);
  }

  [data-fresh='stale'] .dot {
    background: var(--warn);
  }
</style>
