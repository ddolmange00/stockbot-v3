<script lang="ts">
  /**
   * 계좌 — plan/UI.md §5.5 · §20. [국장 · 미장 · 합산(환산 명시)] 토글.
   * Toss 실계좌(`ui.account.v1`, 읽기 전용 — TossAccount): 시장마다 따로 본 보유·예수금·NAV·실현, 합산은 표시용 환산값뿐.
   * Shadow 가상 장부(러너 장부)는 2026-09-26 대표님 결정으로 자동매매 · 포트폴리오로 옮겼다(실계좌 숫자와 섞지 않는다).
   * TERDIEN 시안(2026-10-19): 시장 선택은 머리 줄 오른쪽 세그먼트, 첫 줄 = 요약.
   */
  import { tabPath } from '../../nav';
  import PageFrame from '../PageFrame.svelte';
  import TossAccount from './TossAccount.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import { VIEW_WORD, type AccountView } from './view';

  let { tab }: { tab: string } = $props();

  /** [국장 · 미장 · 합산] — 합산 = 환산 명시 표시용(두 계좌는 따로 굴러간다). */
  let view = $state<AccountView>('KR');
  const VIEWS = (['KR', 'US', 'ALL'] as const).map((id) => ({ id, label: VIEW_WORD[id] }));
</script>

<PageFrame page="account" {tab} tabHref={(t) => tabPath('account', t)}>
  {#snippet lead()}
    <Segmented label="시장" options={VIEWS} value={view} onchange={(v) => (view = v)} />
  {/snippet}
  <TossAccount {tab} {view} />
</PageFrame>
