<script lang="ts">
  /**
   * 자동매매 · 포트폴리오(2026-10-21 정보구조 v2, 시안 V2AutoPortfolio) — 계좌 셋: 섀도우(러너 가상 장부 — PortfolioTab) · 모의투자(KIS 모의 계좌 —
   * PaperTab) · 실계좌 TOSS(조회만 — 옛 계좌 페이지 TossAccount, 안쪽 보유·현금 · 체결 · 계획 준수). 시장(국장 · 미장)은 자동매매 맨 위 한 곳의
   * 선택을 그대로 받는다(세 계좌 같은 시장). 고른 계좌는 주소 `?a=` · `?t=` 에 남긴다(히스토리를 늘리지 않음 — 옛 `/account/*` · `/auto/paper`
   * 주소가 이 자리로 넘어온다). 세 계좌의 숫자는 섞지 않는다(실계좌 숫자와 가상 장부는 따로 — 2026-09-26 대표님 결정). 두 시장 합산(표시용
   * 환산)은 섀도우 · 실계좌 화면 안의 칩으로 남는다.
   */
  import { PORTFOLIO_ACCOUNTS, TOSS_TABS, type PortfolioAccount } from '../../nav';
  import type { RuntimeMarket } from '../../data/runtime';
  import { router } from '../../router.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import ToggleChip from '../../widgets/ToggleChip.svelte';
  import TossAccount from '../account/TossAccount.svelte';
  import PaperTab from './PaperTab.svelte';
  import PortfolioTab from './PortfolioTab.svelte';

  let { market }: { market: RuntimeMarket } = $props();

  type TossTab = (typeof TOSS_TABS)[number]['id'];

  function readAccount(): PortfolioAccount {
    const a = typeof location === 'undefined' ? null : new URLSearchParams(location.search).get('a');
    return a === 'paper' || a === 'toss' ? a : 'shadow';
  }
  function readToss(): TossTab {
    const t = typeof location === 'undefined' ? null : new URLSearchParams(location.search).get('t');
    return t === 'fills' || t === 'plan' ? t : 'holdings';
  }

  let account = $state<PortfolioAccount>(readAccount());
  let toss = $state<TossTab>(readToss());
  // 주소가 바뀌면(옛 주소에서 넘어옴 · 뒤로 가기) 다시 읽는다.
  $effect(() => {
    void router.route;
    account = readAccount();
    toss = readToss();
  });

  function write() {
    const params = new URLSearchParams(location.search);
    if (account === 'shadow') params.delete('a');
    else params.set('a', account);
    if (account === 'toss' && toss !== 'holdings') params.set('t', toss);
    else params.delete('t');
    const qs = params.toString();
    history.replaceState(history.state, '', `${location.pathname}${qs ? `?${qs}` : ''}`);
  }

  /** 실계좌 두 시장 합산(토스 원화 개요 · 자본 스냅샷 환산 — 표시용, 두 계좌는 따로 굴러간다). */
  let tossCombined = $state(false);

  /** 계좌 줄 옆 한 줄 — 그 계좌가 무엇인지(체결 방식 · 권한). 값이 아니라 계좌 종류의 고정 설명. */
  const META: Record<PortfolioAccount, string> = {
    shadow: '러너 가상 장부 · 가상 체결',
    paper: 'KIS 모의투자 계좌',
    toss: 'TOSS 실계좌 잔고 조회',
  };
</script>

<div class="host">
  <div class="pick">
    <Segmented
      label="계좌"
      options={PORTFOLIO_ACCOUNTS}
      value={account}
      onchange={(a) => {
        account = a;
        write();
      }}
    />
    <span class="meta">{META[account]}</span>
    {#if account === 'toss'}<span class="ro">조회 전용 · 주문 없음</span>{/if}
  </div>
  {#if account === 'toss'}
    <div class="pick">
      <Segmented
        label="실계좌 보기"
        options={TOSS_TABS}
        value={toss}
        onchange={(t) => {
          toss = t;
          write();
        }}
      />
      <ToggleChip label="두 시장 합산(표시용)" pressed={tossCombined} ontoggle={() => (tossCombined = !tossCombined)} />
    </div>
  {/if}
  {#if account === 'paper'}
    <PaperTab {market} />
  {:else if account === 'toss'}
    <TossAccount tab={toss} view={tossCombined ? 'ALL' : market} />
  {:else}
    <PortfolioTab {market} />
  {/if}
</div>

<style>
  .host {
    display: grid;
    gap: var(--sp-16);
    min-width: 0;
  }

  .pick {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--sp-8) var(--sp-16);
  }

  .meta {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .ro {
    margin-left: auto;
    height: 24px;
    padding: 0 8px;
    display: inline-flex;
    align-items: center;
    border-radius: 4px;
    background: var(--s2);
    color: var(--ink2);
    font-size: var(--fs-12);
  }
</style>
