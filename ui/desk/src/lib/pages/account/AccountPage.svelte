<script lang="ts">
  /**
   * 계좌 — plan/UI.md §5.5 · §20. [국장 · 미장 · 합산(환산 명시)] 토글.
   * Toss 실계좌(`ui.account.v1`, 읽기 전용 — TossAccount): 시장마다 따로 본 보유·예수금·NAV·실현, 합산은 표시용 환산값뿐.
   * Shadow 가상 장부(러너 장부)는 2026-09-26 대표님 결정으로 자동매매 · 포트폴리오로 옮겼다(실계좌 숫자와 섞지 않는다).
   */
  import { router } from '../../router.svelte';
  import { tabPath } from '../../nav';
  import PageFrame from '../PageFrame.svelte';
  import TossAccount from './TossAccount.svelte';
  import { VIEW_WORD, type AccountView } from './view';

  let { tab }: { tab: string } = $props();

  /** [국장 · 미장 · 합산] — 합산 = 환산 명시 표시용(두 계좌는 따로 굴러간다). */
  let view = $state<AccountView>('KR');
</script>

<PageFrame page="account" {tab} tabHref={(t) => tabPath('account', t)}>
  <div class="page">
    <div class="toggle" role="group" aria-label="시장">
      {#each ['KR', 'US', 'ALL'] as const as m (m)}
        <button type="button" class="chip" aria-pressed={view === m} onclick={() => (view = m)}>{VIEW_WORD[m]}</button>
      {/each}
      <!-- 계좌 값이 도착해도 밀리지 않게 토글 줄 오른쪽에(§11 레이아웃 이동 0). -->
      <a class="moved" href={router.href(tabPath('auto', 'portfolio'))}>가상 장부 → 자동매매 · 포트폴리오</a>
    </div>

    <TossAccount {tab} {view} />
  </div>
</PageFrame>

<style>
  .page {
    display: grid;
    gap: var(--sp-24);
    min-width: 0;
  }

  .toggle {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .chip {
    font-size: var(--fs-13);
    color: var(--ink2);
    background: none;
    border: 1px solid var(--line);
    border-radius: 999px;
    padding: 4px 12px;
    cursor: pointer;
  }

  .chip[aria-pressed='true'] {
    color: var(--ink);
    border-color: var(--ink2);
  }

  .moved {
    margin-left: auto;
    align-self: center;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }
</style>
