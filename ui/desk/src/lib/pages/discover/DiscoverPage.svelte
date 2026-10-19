<script lang="ts">
  /**
   * 시장 후보 페이지 — plan/UI.md §5.3 · 계약 §17(단계 4) · DESK-1018 §3.7. 2026-10-20 정민님 승인 개편: 셋업 · 관심 · 회사 순위 세 서브탭,
   * 국장·미장 같은 깊이. 셋업 = 일봉 셋업 표 `ui.setup_screen.v1` + 러너 목록 `ui.lists.v1`(워치 · 후보 · 보유를 칩으로 — 옛 후보 · 워치 탭),
   * 관심 = `ui.lists.v1` 관심, 회사 순위 = `ui.screener.v1`(가치 · 품질 · 모멘텀 팩터 스크린 · 태그 edge — 러너는 읽지 않음).
   * 옛 주소(`/discover/candidates` · `/discover/botwatch`)는 라우터가 셋업의 그 칩으로 넘긴다(nav.ts `LEGACY_DISCOVER_TAB`).
   */
  import { tabPath } from '../../nav';
  import PageFrame from '../PageFrame.svelte';
  import ScreenerTab from './ScreenerTab.svelte';
  import SetupsTab from './SetupsTab.svelte';
  import InterestTab from './InterestTab.svelte';

  let { tab }: { tab: string } = $props();
</script>

<PageFrame page="discover" {tab} tabHref={(t) => tabPath('discover', t)}>
  {#if tab === 'watch'}
    <InterestTab />
  {:else if tab === 'screener'}
    <ScreenerTab />
  {:else}
    <SetupsTab />
  {/if}
</PageFrame>
