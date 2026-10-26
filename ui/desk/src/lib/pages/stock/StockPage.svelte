<script lang="ts">
  /**
   * 종목 — 2026-10-21 정보구조 v2: 종목분석(기본 — 주소 `/analysis/:시장/:종목/:칸`, AnalysisPage) · 관심종목(`/stock/watch` — 옛 시장 후보 · 관심)
   * · 꿀종목(`/stock/screener` — 회사 등급 S 목록 + 러너 사실 겹침, `ui.screener.v1` discover — 러너는 읽지 않음). 두 목록의 시장 선택은
   * 시장 후보 상태(discoverState)를 그대로 쓴다. 두 목록은 처음 열 때 받는다(종목분석 청크를 키우지 않게). 화면 재설계는 v2 2단계.
   */
  import { tabPath } from '../../nav';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import AnalysisPage from '../analysis/AnalysisPage.svelte';
  import PageFrame from '../PageFrame.svelte';

  const LISTS = {
    watch: () => import('../discover/InterestTab.svelte'),
    screener: () => import('../discover/ScreenerTab.svelte'),
  } as const;

  let { tab, market, symbol }: { tab: string; market: string | null; symbol: string | null } = $props();
</script>

{#if tab === 'watch' || tab === 'screener'}
  <PageFrame page="stock" {tab} tabHref={(t) => tabPath('stock', t)}>
    {#await LISTS[tab]()}
      <SkLines lines={10} />
    {:then mod}
      <mod.default />
    {:catch e}
      <p class="err">탭을 불러오지 못함 — {e instanceof Error ? e.message : String(e)}</p>
    {/await}
  </PageFrame>
{:else}
  <AnalysisPage {tab} {market} {symbol} />
{/if}

<style>
  .err {
    font-size: var(--fs-13);
    color: var(--ink2);
  }
</style>
