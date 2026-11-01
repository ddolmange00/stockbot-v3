<script lang="ts">
  /**
   * 자동매매 — plan/UI.md §5.2 · 2026-10-21 정보구조 v2(시안 V2AutoSetups · V2AutoPortfolio) · DESK-1101 §5-1: 후보(옛 셋업) · 포트폴리오 ·
   * 수익 · 전략(§5-7 — 배포된 패키지와 규칙 요약, StrategyTab). 측정 전용이던 복기·검증 탭은 FIX-1025 E8 로 지웠다(옛 주소 /auto/review · /auto/setups 는 후보로).
   * - 시장(국장 · 미장)은 맨 위 한 곳 — 후보 · 포트폴리오가 같은 선택을 따른다(`discoverState.market`, 주소 `?m=`).
   * - 후보 = 그 시장 러너 화면(MarketDesk — §16 러너 원천) 한 판: 진행 단계 → 요약 → 운용 상태 → 후보 표(CandidatesTab — AI 최종 선정,
   *   묶음 탭 `?g=` · 표 + 오른쪽 상세 · 폰 시트, DESK-1101 §5-4 시안 A) → 오늘 판독. 보유 자세히 · 섹터 · 보유는 포트폴리오에만.
   * - 포트폴리오 = 섀도우(러너 가상 장부 §18) · 모의투자(KIS 모의 계좌) · 실계좌 TOSS(조회만) — `?a=` · `?t=`.
   * 실거래 계좌 켜기 패널(STAGE-BOUNDARIES §9-6)은 포트폴리오 · 실계좌 TOSS 화면에만 있다(정민님 10-25 "실거래탭 들어갔을 때만" — PortfolioHost).
   */
  import type { DiscoverMarket } from '../../data/discover';
  import { tabPath } from '../../nav';
  import Segmented from '../../widgets/Segmented.svelte';
  import PageFrame from '../PageFrame.svelte';
  import { discoverState } from '../discover/state.svelte';
  import type { AiSelectionFeed } from './aiSelectionFeed.svelte';
  import CandidatesTab from './CandidatesTab.svelte';
  import MarketDesk from './MarketDesk.svelte';
  import PortfolioHost from './PortfolioHost.svelte';
  import PnlTab from './PnlTab.svelte';
  import StrategyTab from './StrategyTab.svelte';

  let { tab }: { tab: string } = $props();

  discoverState.fromUrl();
  const MARKETS = [
    { id: 'KR', label: '국장' },
    { id: 'US', label: '미장' },
  ] as const;
</script>

<PageFrame page="auto" {tab} tabHref={(t) => tabPath('auto', t)}>
  <div class="body" class:pf={tab === 'portfolio' || tab === 'pnl'}>
  <!-- 시장 — 첫 줄(요약 · 계좌 줄) 오른쪽 끝에 얹는다(시안: 하위 탭 줄 오른쪽). 폰은 제 줄. -->
  <div class="mk">
    <Segmented label="시장" options={MARKETS} value={discoverState.market} onchange={(m: DiscoverMarket) => discoverState.setMarket(m)} />
  </div>
  {#if tab === 'portfolio'}
    <PortfolioHost market={discoverState.market} />
  {:else if tab === 'pnl'}
    <PnlTab market={discoverState.market} />
  {:else if tab === 'strategy'}
    <StrategyTab market={discoverState.market} />
  {:else}
    {#key discoverState.market}
      <MarketDesk market={discoverState.market}>
        {#snippet board(feed: AiSelectionFeed)}<CandidatesTab market={discoverState.market} {feed} />{/snippet}
      </MarketDesk>
    {/key}
  {/if}
  </div>
</PageFrame>

<style>
  .body {
    position: relative;
    display: grid;
    gap: var(--sp-16);
    min-width: 0;
  }

  .mk {
    position: absolute;
    top: 0;
    right: 0;
    z-index: 1;
  }

  /* 첫 줄이 시장 선택 밑으로 들어가지 않게 — 요약 줄 · 계좌 줄 오른쪽을 비운다. */
  .body :global(.desk > .summary),
  .body :global(.host > .pick:first-child),
  .body :global(.pnl > .pick:first-child) {
    padding-right: 132px;
  }

  @media (max-width: 760px) {
    /* 폰 글자 하한 13px(정민님 10-26 폰 문법) — 이 페이지 안에서 12px 토큰을 쓰는 보조 글자도 13px 로(폰 토큰은 mobile.css 가 13 으로 올린
       --fs-aux 와 같은 값). 페이지 밖(셸 · 다른 페이지)은 건드리지 않는다. */
    .body {
      --fs-12: 13px;
    }

    .mk {
      position: static;
      display: flex;
      justify-content: flex-end;
    }

    /* 포트폴리오는 폰에서도 계좌 선택과 한 줄(정민님 10-27 "버튼들 ui개선" — 시안 V2: [모의투자 | 실계좌] ··· [국장 | 미장]). */
    .body.pf .mk {
      position: absolute;
    }

    .body :global(.desk > .summary),
    .body :global(.host > .pick:first-child) {
      padding-right: 0;
    }
  }
</style>
