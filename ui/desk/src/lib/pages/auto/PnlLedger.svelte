<script lang="ts">
  /**
   * 주문 · 체결 기록(포트폴리오 › 모의투자에서 수익으로 옮김 — DESK-1101 §5-5 · §5-10): 수익 답과 같은 모의 계좌(`account_id`)의
   * `ui.runtime_account.v1` 장부를 요청 때 읽어 기존 `LedgerBook` 을 그대로 그린다(체결마다 서버 실현손익 · 손익률, 오늘 실현 합계).
   * 다시 읽는 계기 = 그 시장 계좌 주제의 새 스냅샷. 늦게 온 이전 계좌 응답은 버린다.
   */
  import { requestJson, type RequestError } from '../../data/http';
  import type { RuntimeMarket } from '../../data/runtime';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import LedgerBook from './LedgerBook.svelte';
  import { accountPath, parsePaperBook, type PaperBook } from './paper';

  let { market, accountId, trigger }: { market: RuntimeMarket; accountId: string; trigger: string } = $props();

  let book = $state.raw<PaperBook | null>(null);
  let error = $state.raw<RequestError | null>(null);
  let seq = 0;

  function load() {
    const mine = ++seq;
    void requestJson(accountPath(market, accountId), { method: 'GET' }, parsePaperBook).then((got) => {
      if (mine !== seq) return;
      if (got.ok) {
        book = got.value;
        error = null;
      } else {
        error = got.error;
      }
    });
  }

  $effect(() => {
    void trigger;
    void market;
    void accountId;
    load();
  });

  const shown = $derived(book !== null && book.env.data.market === market && book.selection.account_id === accountId ? book : null);
</script>

{#if shown}
  <LedgerBook d={shown.env.data} />
{:else if error}
  <p class="why">
    <span use:tip={`${error.status ? `${error.status} ` : ''}${error.code} — ${error.message}`}>주문 · 체결 기록을 받지 못함</span>
    <button type="button" class="link" onclick={load}>다시</button>
  </p>
{:else}
  <SkLines lines={6} />
{/if}

<style>
  .why {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .link {
    margin-left: var(--sp-8);
    padding: 0;
    border: 0;
    background: none;
    color: var(--ink);
    font: inherit;
    text-decoration: underline;
    cursor: pointer;
  }
</style>
