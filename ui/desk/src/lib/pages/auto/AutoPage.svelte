<script lang="ts">
  /**
   * 자동매매 — plan/UI.md §5.2 · 2026-10-21 정보구조 v2: 셋업 · 포트폴리오 · 복기·검증.
   * 셋업 = 옛 시장 후보 · 셋업(일봉 셋업 표 + 러너 목록 칩, `?s=` · `?m=`) 위, 그 시장의 러너 국장 · 미장 화면(MarketDesk — §16 러너 원천) 아래.
   * 포트폴리오 = 섀도우(러너 가상 장부 §18) · 모의투자(KIS 모의 계좌) · 실계좌 TOSS(옛 계좌 페이지, 조회만) — 안쪽 선택 `?a=` · `?t=`.
   * 맨 위 = 실거래 계좌 켜기 패널(STAGE-BOUNDARIES §9-6 — 탭과 상관없이 늘 보인다: 실거래가 켜져 있는지는 어느 탭에서든 먼저 알아야 한다).
   * 화면 다듬기(셋업 보드 · 포트폴리오 배치)는 v2 2단계 몫 — 이 단계는 자리만 옮겼다.
   */
  import { tabPath } from '../../nav';
  import PageFrame from '../PageFrame.svelte';
  import SetupsTab from '../discover/SetupsTab.svelte';
  import { discoverState } from '../discover/state.svelte';
  import LivePanel from './LivePanel.svelte';
  import MarketDesk from './MarketDesk.svelte';
  import PortfolioHost from './PortfolioHost.svelte';
  import ReviewTab from './ReviewTab.svelte';

  let { tab }: { tab: string } = $props();
</script>

<PageFrame page="auto" {tab} tabHref={(t) => tabPath('auto', t)}>
  <LivePanel />
  {#if tab === 'portfolio'}
    <PortfolioHost />
  {:else if tab === 'review'}
    <ReviewTab />
  {:else}
    <div class="setups">
      <SetupsTab />
      <!-- 셋업 표의 시장 선택(`?m=`)을 따라 그 시장의 러너 화면을 아래에. -->
      {#key discoverState.market}
        <MarketDesk market={discoverState.market} />
      {/key}
    </div>
  {/if}
</PageFrame>

<style>
  .setups {
    display: grid;
    gap: var(--sp-24);
    min-width: 0;
  }
</style>
