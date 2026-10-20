<script lang="ts">
  /**
   * 미결제 상위 행사가(v2 매크로 — 시안 V2Macro 'K200 옵션 변동성') — 근월 체인(`k200_options.chains[0]`, KRX 일별)의 행사가별 미결제를
   * 콜 · 풋 각각 큰 순 셋(순서만 — 값은 서버 것). 전일 대비 미결제는 라우트가 최신 세션만 축약해 원인 한 줄.
   */
  import { expiryText, type K200Options } from '../../data/macroPanel';

  let { k }: { k: K200Options } = $props();

  const chain = $derived(k.chains[0] ?? null);
  const top = $derived.by(() => {
    if (!chain) return [];
    const pick = (side: 'call' | 'put') =>
      chain.rows
        .filter((r) => r[side].open_interest !== null)
        .sort((a, b) => (b[side].open_interest as number) - (a[side].open_interest as number))
        .slice(0, 3)
        .map((r) => ({ side, strike: r.strike, oi: r[side].open_interest as number, iv: r[side].iv }));
    return [...pick('call'), ...pick('put')];
  });
</script>

{#if chain}
  <div class="oi">
    <h3 class="st">미결제 상위 행사가 · {expiryText(chain.expiry)}</h3>
    {#if top.length === 0}
      <p class="dim">{chain.rows_blank_reason ?? '행사가 미결제 값 없음'}</p>
    {:else}
      <table>
        <thead><tr><th></th><th class="r">행사가</th><th class="r">미결제</th><th class="r">IV</th></tr></thead>
        <tbody>
          {#each top as o (o.side + o.strike)}
            <tr>
              <td><span class="tag {o.side}">{o.side === 'call' ? '콜' : '풋'}</span></td>
              <td class="r tnum">{o.strike}</td>
              <td class="r tnum">{o.oi.toLocaleString('ko-KR')}</td>
              <td class="r tnum dim">{o.iv === null ? '—' : `${o.iv.toFixed(2)}`}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
    <p class="note">전일 대비 미결제 — 서버가 최신 세션 체인만 축약해 보내 이전 세션 값이 없다(계약 공백) · {k.attribution}</p>
  </div>
{/if}

<style>
  .oi {
    margin-top: var(--sp-16);
    max-width: 520px;
  }

  .st {
    margin: 0 0 6px;
    font-size: var(--fs-14);
    font-weight: 600;
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-14);
  }

  th {
    font-weight: 500;
    font-size: var(--fs-12);
    color: var(--ink3);
    text-align: left;
    padding: 0 12px 6px 0;
    border-bottom: 1px solid var(--line);
  }

  td {
    padding: 5px 12px 5px 0;
    border-bottom: 1px solid var(--line);
  }

  .r {
    text-align: right;
  }

  .tag {
    display: inline-flex;
    height: 20px;
    align-items: center;
    padding: 0 6px;
    border-radius: 4px;
    font-size: var(--fs-12);
  }

  .tag.call {
    color: var(--up);
    background: var(--up-soft, rgb(204 31 54 / 0.1));
  }

  .tag.put {
    color: var(--down);
    background: var(--down-soft, rgb(26 98 204 / 0.1));
  }

  .dim {
    color: var(--ink3);
  }

  .note {
    margin: 8px 0 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
