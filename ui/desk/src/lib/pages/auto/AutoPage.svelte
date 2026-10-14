<script lang="ts">
  /**
   * 자동매매 — plan/UI.md §5.2. 국장·미장 = 단계 2(§16 러너 원천, 같은 배치·같은 깊이), 포트폴리오 · 복기·검증 = 단계 5(§18 러너
   * 원천 — Shadow 가상 장부의 정본 자리, 2026-09-26 대표님 결정으로 계좌 페이지에서 옮김). 모의투자 = 계좌 선택형 §16 계좌 모델
   * (2026-10-04 대표님 신설 지시 — KIS 모의투자 계좌의 장부, `?account=`). 맨 위 = 실거래 계좌 켜기 패널(STAGE-BOUNDARIES §9-6 —
   * 탭과 상관없이 늘 보인다: 실거래가 켜져 있는지는 어느 탭에서든 먼저 알아야 한다).
   */
  import { tabPath } from '../../nav';
  import PageFrame from '../PageFrame.svelte';
  import LivePanel from './LivePanel.svelte';
  import MarketDesk from './MarketDesk.svelte';
  import PaperTab from './PaperTab.svelte';
  import PortfolioTab from './PortfolioTab.svelte';
  import ReviewTab from './ReviewTab.svelte';

  let { tab }: { tab: string } = $props();
</script>

<PageFrame page="auto" {tab} tabHref={(t) => tabPath('auto', t)}>
  <LivePanel />
  {#if tab === 'kr' || tab === 'us'}
    {#key tab}
      <MarketDesk market={tab === 'kr' ? 'KR' : 'US'} />
    {/key}
  {:else if tab === 'paper'}
    <PaperTab />
  {:else if tab === 'portfolio'}
    <PortfolioTab />
  {:else}
    <ReviewTab />
  {/if}
</PageFrame>
