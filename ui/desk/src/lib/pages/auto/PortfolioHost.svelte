<script lang="ts">
  /**
   * 자동매매 · 포트폴리오(2026-10-21 정보구조 v2) — 계좌 셋: 섀도우(러너 가상 장부 — PortfolioTab) · 모의투자(KIS 모의 계좌 — PaperTab) ·
   * 실계좌 TOSS(조회만 — 옛 계좌 페이지 TossAccount, 안쪽 보유·현금 · 체결 · 계획 준수). 고른 계좌는 주소 `?a=` · `?t=` 에 남긴다
   * (히스토리를 늘리지 않음 — 옛 `/account/*` · `/auto/paper` 주소가 이 자리로 넘어온다). 국장 · 미장 구분은 각 계좌 화면이 가진다.
   * 세 계좌의 숫자는 섞지 않는다(실계좌 숫자와 가상 장부는 따로 — 2026-09-26 대표님 결정).
   */
  import { PORTFOLIO_ACCOUNTS, TOSS_TABS, type PortfolioAccount } from '../../nav';
  import { router } from '../../router.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import TossAccount from '../account/TossAccount.svelte';
  import { VIEW_WORD, type AccountView } from '../account/view';
  import PaperTab from './PaperTab.svelte';
  import PortfolioTab from './PortfolioTab.svelte';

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

  /** 실계좌 [국장 · 미장 · 합산] — 합산 = 환산 명시 표시용(두 계좌는 따로 굴러간다). */
  let view = $state<AccountView>('KR');
  const VIEWS = (['KR', 'US', 'ALL'] as const).map((id) => ({ id, label: VIEW_WORD[id] }));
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
    {#if account === 'toss'}
      <Segmented
        label="실계좌 보기"
        options={TOSS_TABS}
        value={toss}
        onchange={(t) => {
          toss = t;
          write();
        }}
      />
      <Segmented label="시장" options={VIEWS} value={view} onchange={(v) => (view = v)} />
    {/if}
  </div>
  {#if account === 'paper'}
    <PaperTab />
  {:else if account === 'toss'}
    <TossAccount tab={toss} {view} />
  {:else}
    <PortfolioTab />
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
</style>
