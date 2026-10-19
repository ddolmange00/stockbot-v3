<script lang="ts">
  /**
   * 폰 "더보기" 시트 — TERDIEN 시안 PhoneMore: 검색 알약 · 계좌 · 시스템 · 지도·자료실(하위 탭 한 줄 + ›) · 테마 [라이트·다크·시스템] ·
   * 모션 줄이기 스위치 · 데이터 신선도(표면 스냅샷 · 변경 스트림 — 셸이 받는 값만) · 이름 줄.
   */
  import { desk } from '../../data/client.svelte';
  import { ago, kstStamp } from '../../format';
  import { defaultTab, pageDef, tabPath, type PageId } from '../../nav';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import Drawer from '../Drawer.svelte';
  import { freshness } from '../freshness';
  import { PAGE_ICON } from '../icons';
  import { overlays, type OverlayEntry } from '../overlay.svelte';
  import { THEME_LABEL, prefs, type ThemePref } from '../prefs.svelte';

  let { entry }: { entry: OverlayEntry } = $props();

  const MORE: PageId[] = ['account', 'system', 'atlas'];
  const THEMES = (['light', 'dark', 'system'] as const).map((id) => ({ id, label: THEME_LABEL[id] }));
  const fresh = $derived(freshness(desk.safety, desk.ws));
  const ws = $derived(
    desk.ws.status === 'open' ? '연결됨' : desk.ws.status === 'disabled' ? (desk.ws.reason ?? '비활성') : desk.ws.status === 'closed' ? '끊김' : '연결 중',
  );

  function go(id: PageId) {
    overlays.close(entry.id, false);
    router.gotoPage(id);
  }

  function search() {
    overlays.close(entry.id, false);
    overlays.open('modal', { type: 'palette' });
  }
</script>

<Drawer {entry} title="더보기">
  <button type="button" class="search" onclick={search}>
    <svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true"><circle cx="11" cy="11" r="7" /><path d="M20 20l-3.5-3.5" /></svg>
    종목·페이지 검색
  </button>

  <nav aria-label="페이지">
    {#each MORE as id (id)}
      <a
        class="item"
        href={router.href(tabPath(id, defaultTab(id)))}
        onclick={(e) => {
          e.preventDefault();
          go(id);
        }}
      >
        <svg class="pi" viewBox="0 0 24 24" width="20" height="20" aria-hidden="true"><path d={PAGE_ICON[id]} /></svg>
        <span class="t"><span class="n">{pageDef(id).label}</span><span class="q">{pageDef(id).tabs.map((t) => t.label).join(' · ')}</span></span>
        <svg class="chev" viewBox="0 0 24 24" width="12" height="12" aria-hidden="true"><path d="M9 6l6 6-6 6" /></svg>
      </a>
    {/each}
  </nav>

  <div class="row">
    <span class="rl">테마</span>
    <Segmented label="테마" options={THEMES} value={prefs.theme} onchange={(t: ThemePref) => prefs.setTheme(t)} />
  </div>
  <div class="row">
    <span class="rl" id="more-rm">모션 줄이기</span>
    <button type="button" class="sw" role="switch" aria-checked={prefs.reduceMotion} aria-labelledby="more-rm" onclick={() => prefs.toggleMotion()}></button>
  </div>

  <p class="fh">데이터 신선도</p>
  <dl class="fresh" data-fresh={fresh.status}>
    <dt><span class="dot" aria-hidden="true"></span>화면 데이터</dt>
    <dd>{fresh.label}{#if fresh.asOf} · {kstStamp(fresh.asOf, now.ms)} ({ago(fresh.asOf, now.ms)}){/if}</dd>
    <dt><span class="dot ws" data-ws={desk.ws.status} aria-hidden="true"></span>변경 스트림</dt>
    <dd>{ws}</dd>
  </dl>
  <p class="brand">TERDIEN STOCK TRADING DESK</p>
</Drawer>

<style>
  .search {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    height: 40px;
    padding: 0 12px;
    margin-bottom: 6px;
    border: 1px solid var(--line2);
    border-radius: 999px;
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  svg {
    fill: none;
    stroke: currentColor;
    stroke-width: 1.7;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .search svg {
    stroke-width: 2;
  }

  .item {
    display: grid;
    grid-template-columns: 20px minmax(0, 1fr) 12px;
    align-items: center;
    gap: 12px;
    min-height: 56px;
    border-bottom: 1px solid var(--line);
  }

  .t {
    display: grid;
    min-width: 0;
  }

  .n {
    font-size: var(--fs-14);
    font-weight: 600;
  }

  .q {
    font-size: var(--fs-12);
    color: var(--ink2);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .chev {
    color: var(--ink3);
    stroke-width: 2;
  }

  .row {
    display: grid;
    grid-template-columns: 1fr auto;
    align-items: center;
    min-height: 52px;
    border-bottom: 1px solid var(--line);
  }

  .rl {
    font-size: var(--fs-14);
    font-weight: 600;
  }

  /* 스위치 — 켜짐 = 잉크 면, 손잡이 오른쪽(시안 PhoneMore .sw). */
  .sw {
    position: relative;
    width: 40px;
    height: 24px;
    border-radius: 12px;
    background: var(--line2);
    transition: background var(--dur-hover) var(--ease);
  }

  .sw::after {
    content: '';
    position: absolute;
    top: 3px;
    left: 3px;
    width: 18px;
    height: 18px;
    border-radius: 50%;
    background: var(--s1);
    box-shadow: 0 1px 2px rgb(0 0 0 / 0.2);
    transition: transform var(--dur-drawer) var(--ease);
  }

  .sw[aria-checked='true'] {
    background: var(--ink);
  }

  .sw[aria-checked='true']::after {
    transform: translateX(16px);
  }

  .fh {
    padding: 12px 0 4px;
    font-size: var(--fs-12);
    font-weight: 600;
    color: var(--ink2);
  }

  .fresh {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 0 12px;
    font-size: var(--fs-13);
  }

  .fresh dt,
  .fresh dd {
    margin: 0;
    padding: 5px 0;
    border-bottom: 1px solid var(--line);
  }

  .fresh dt {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .fresh dd {
    text-align: right;
    font: 400 var(--fs-12) / 1.5 var(--f-mono);
    color: var(--ink2);
  }

  .dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--ink3);
  }

  [data-fresh='live'] .dot:not(.ws),
  .ws[data-ws='open'] {
    background: var(--live);
  }

  [data-fresh='stale'] .dot:not(.ws),
  .ws[data-ws='connecting'] {
    background: var(--warn);
  }

  .brand {
    padding-top: 10px;
    font: 400 var(--fs-12) / 1.4 var(--f-mono);
    color: var(--ink2);
  }
</style>
