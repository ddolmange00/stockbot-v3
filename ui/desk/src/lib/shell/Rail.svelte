<script lang="ts">
  /**
   * 왼쪽 레일 — plan/UI.md §4.4. 페이지 7개 + 숫자키, 접으면 아이콘만(56px). 접어도 링크마다 접근 이름이 있다.
   * 접기·펼치기 단추는 상단 바 마크 오른쪽 아이콘 하나(railState.svelte.ts — 2026-09-27 대표님), 레일은 상태를 읽기만 한다.
   * 아래쪽에 데이터 신선도(모양·색·글자로 구별 — 색만으로 구별하지 않음)와 표면 스냅샷 as-of. 누르면 주의 목록,
   * 사유는 마우스 올림과 키보드 포커스 모두에서 툴팁으로 보인다. 폰(≤760px)에서는 숨고 하단 탭 바가 대신한다.
   */
  import { untrack } from 'svelte';
  import { desk } from '../data/client.svelte';
  import { ago, kstStamp } from '../format';
  import { PAGES, tabPath, defaultTab, type PageId } from '../nav';
  import { now } from '../now.svelte';
  import { router } from '../router.svelte';
  import Skeleton from '../widgets/state/Skeleton.svelte';
  import { freshness } from './freshness';
  import { PAGE_ICON } from './icons';
  import { overlays } from './overlay.svelte';
  import { rail } from './railState.svelte';
  import { tip } from './tooltip.svelte';
  import { contractGaps } from './gaps.svelte';

  let { onprefetch }: { onprefetch: (page: PageId) => void } = $props();

  const collapsed = $derived(rail.collapsed);

  // TERDIEN 시안 레일 아래 원천별 신선도 4줄(일봉 종가일 · 분봉 나이 · 공시·뉴스 마지막 수신 · US 일봉)은 셸이 받는 계약에 없다 —
  // 표면 스냅샷 + 변경 스트림만 적고, 공백은 첫 화면에서 한 번 등록한다(페이지마다 따로 쌓지 않게).
  $effect(() => {
    untrack(() =>
      contractGaps.register(
        '레일 원천별 신선도(일봉 종가일 · 분봉 나이 · 공시·뉴스 마지막 수신 · US 일봉)',
        '셸 계약(ui.safety.v1 surface_snapshot · ui.health.v1)에 원천별 마지막 수신 시각 없음 — ui.health.v1 sources 파싱 또는 원천 신선도 계약 필요',
      ),
    );
  });

  const current = $derived(router.route.kind === 'page' ? router.route.page : null);
  const fresh = $derived(freshness(desk.safety, desk.ws));

  function pageHref(id: PageId): string {
    return id === 'analysis' ? '/analysis' : tabPath(id, defaultTab(id));
  }

  function go(event: MouseEvent, id: PageId) {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    router.gotoPage(id);
  }
</script>

<nav id="desk-rail" class="rail" class:collapsed aria-label="페이지">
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
          <svg viewBox="0 0 24 24" width="17" height="17" aria-hidden="true"><path d={PAGE_ICON[p.id]} /></svg>
          <span class="lbl">{p.label}</span>
          <span class="key" aria-hidden="true">{p.key}</span>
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
  </div>
</nav>

<style>
  /* TERDIEN 시안 레일(Main .rail): 폭 200 · 줄 36 · 13.5px · 고른 줄 = 면 --s3 + 잉크 600(옆 줄무늬 없음) · 숫자키는 흐린 고정폭. */
  .rail {
    position: sticky;
    top: var(--masthead-h);
    height: calc(100dvh - var(--masthead-h));
    width: var(--rail-w);
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    gap: var(--sp-16);
    padding: 10px 8px;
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
    gap: 1px;
  }

  a {
    display: flex;
    align-items: center;
    gap: 11px;
    height: var(--rail-row-h);
    padding: 0 11px;
    border-radius: var(--r-ctl);
    color: var(--ink2);
    font-size: var(--fs-body);
    white-space: nowrap;
    transition:
      background var(--dur-hover) var(--ease),
      color var(--dur-hover) var(--ease);
  }

  a:hover {
    background: var(--s2);
    color: var(--ink);
  }

  a:active {
    transform: scale(0.98);
  }

  a[aria-current='page'] {
    background: var(--s3);
    color: var(--ink);
    font-weight: 600;
  }

  svg {
    flex: none;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.7;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .lbl {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
  }

  .key {
    flex: none;
    font: 400 11px / 1 var(--f-mono);
    color: var(--ink3);
  }

  .collapsed a {
    justify-content: center;
    padding: 0;
  }

  .collapsed .lbl,
  .collapsed .key,
  .collapsed .fresh-text {
    display: none;
  }

  .foot {
    display: grid;
    border-top: 1px solid var(--line);
    padding-top: 6px;
  }

  .fresh {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    width: 100%;
    padding: 4px;
    border-radius: var(--r-ctl);
    min-height: 40px;
    text-align: left;
    color: inherit;
    transition: background var(--dur-hover) var(--ease);
  }

  .fresh:hover {
    background: var(--s2);
  }

  .collapsed .fresh {
    justify-content: center;
    align-items: center;
    padding: 8px 0;
  }

  /* 상태 = 모양(● 최신 · ▲ 기준 초과 · × 끊김 · ? 확인 중) + 색 — 접은 레일에서도 색 없이 구별된다. */
  .mark {
    flex: none;
    width: 10px;
    font: 600 11px / 17px var(--f-sans);
    text-align: center;
    color: var(--ink3);
  }

  .collapsed .mark {
    font-size: 13px;
  }

  [data-fresh='live'] .mark {
    color: var(--live);
  }

  [data-fresh='stale'] .mark {
    color: var(--warn);
  }

  .fresh-text {
    display: grid;
    grid-template-rows: 17px 17px;
    gap: 2px;
    min-width: 0;
  }

  .fresh-label {
    font-size: 11.5px;
    line-height: 17px;
    color: var(--ink2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .asof {
    font: 400 11px / 17px var(--f-mono);
    color: var(--ink3);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  @media (max-width: 760px) {
    .rail {
      display: none;
    }
  }
</style>
