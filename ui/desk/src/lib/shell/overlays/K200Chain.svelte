<script lang="ts">
  /**
   * 지수 팝오버(P-08)의 코스피200 옵션 체인 표(DESK-1018 §5.6) — `ui.macro_panel.v1` `k200_options.chains`(서버가 등가격 ± 10 행사가로
   * 자른 표, 가까운 월물 넷). 이 칸이 열려 있는 동안 매크로 패널 주제를 Worker 에 요구한다(닫으면 요구 끝). 월물 단추로 고르고, 표 =
   * 콜(종가 · 미결제 · IV) | 행사가 | 풋(IV · 미결제 · 종가), 등가격 행은 굵게, 거래량은 칸 툴팁. 출처 "한국거래소 통계정보"(KRX 약관
   * 제10조③)를 표 아래에 늘 그린다. 값 계산·자르기는 서버 몫 — 화면은 배치만. 상장되지 않은 옆 · 빈 값은 "—" + 사유 점.
   */
  import { demandTopics, desk } from '../../data/client.svelte';
  import { expiryText, type OptionSide } from '../../data/macroPanel';
  import Mark from '../../widgets/state/Mark.svelte';
  import { tip } from '../tooltip.svelte';

  $effect(() => demandTopics('index-popover-k200', ['macroPanel']));

  const k = $derived(desk.macroPanel.env?.data.k200_options ?? null);
  let picked = $state<string | null>(null);
  const chain = $derived(k?.chains.find((c) => c.expiry === picked) ?? k?.chains[0] ?? null);

  const n2 = (v: number) => v.toLocaleString('ko-KR', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  const count = (v: number) => v.toLocaleString('ko-KR');
  const volTip = (s: OptionSide) => (!s.listed ? null : s.volume === null ? (s.volume_blank_reason ?? null) : `거래량 ${count(s.volume)}계약`);
</script>

<section class="chain" aria-label="코스피200 옵션 체인">
  <h3 class="st">코스피200 옵션 체인{#if k?.session}<span class="k"> · {k.session}</span>{/if}</h3>
  {#if k === null}
    <p class="dim">매크로 패널을 받는 중 — 옵션 체인은 그 응답에 실려 옴</p>
  {:else if k.chains.length === 0}
    <p class="dim">{k.session_blank_reason ?? '옵션 일별 행이 아직 없음'}</p>
  {:else if chain}
    <div class="pick" role="group" aria-label="월물">
      {#each k.chains as c (c.expiry)}
        <button type="button" class:on={c.expiry === chain.expiry} aria-pressed={c.expiry === chain.expiry} onclick={() => (picked = c.expiry)}>{expiryText(c.expiry)}</button>
      {/each}
    </div>
    {#if chain.rows.length === 0}
      <p class="dim">{chain.rows_blank_reason ?? '표에 실을 행사가 없음'}</p>
    {:else}
      <div class="tw">
      <table>
        <thead>
          <tr>
            <th scope="col" class="r">콜 종가</th>
            <th scope="col" class="r">미결제</th>
            <th scope="col" class="r" use:tip={'내재변동성 — KRX 표기 그대로(단위 문서 없음)'}>IV</th>
            <th scope="col" class="c">행사가</th>
            <th scope="col" class="r" use:tip={'내재변동성 — KRX 표기 그대로(단위 문서 없음)'}>IV</th>
            <th scope="col" class="r">미결제</th>
            <th scope="col" class="r">풋 종가</th>
          </tr>
        </thead>
        <tbody>
          {#each chain.rows as row (row.strike)}
            {@const c = row.call}
            {@const p = row.put}
            <tr class:atm={row.atm}>
              <td class="r tnum" use:tip={volTip(c)}>{#if c.close === null}<Mark reason={c.close_blank_reason ?? '값 없음'} tone="muted" label="콜 종가" text="—" />{:else}{n2(c.close)}{/if}</td>
              <td class="r tnum">{#if c.open_interest === null}<Mark reason={c.open_interest_blank_reason ?? '값 없음'} tone="muted" label="콜 미결제" text="—" />{:else}{count(c.open_interest)}{/if}</td>
              <td class="r tnum">{#if c.iv === null}<Mark reason={c.iv_blank_reason ?? '값 없음'} tone="muted" label="콜 IV" text="—" />{:else}{n2(c.iv)}{/if}</td>
              <th scope="row" class="c tnum" use:tip={row.atm ? '등가격 — 그날 코스피 200 종가에 가장 가까운 행사가' : null}>{n2(row.strike)}</th>
              <td class="r tnum">{#if p.iv === null}<Mark reason={p.iv_blank_reason ?? '값 없음'} tone="muted" label="풋 IV" text="—" />{:else}{n2(p.iv)}{/if}</td>
              <td class="r tnum">{#if p.open_interest === null}<Mark reason={p.open_interest_blank_reason ?? '값 없음'} tone="muted" label="풋 미결제" text="—" />{:else}{count(p.open_interest)}{/if}</td>
              <td class="r tnum" use:tip={volTip(p)}>{#if p.close === null}<Mark reason={p.close_blank_reason ?? '값 없음'} tone="muted" label="풋 종가" text="—" />{:else}{n2(p.close)}{/if}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      </div>
    {/if}
  {/if}
  {#if k}<p class="note">{k.attribution} · 일별 월물 정규장</p>{/if}
</section>

<style>
  .chain {
    margin-top: var(--sp-12);
  }
  .st {
    font-size: var(--fs-13);
    font-weight: 600;
    margin: 0 0 var(--sp-4);
  }
  .k,
  .dim,
  .note {
    color: var(--ink3);
    font-size: var(--fs-12);
    font-weight: 400;
  }
  .pick {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-4);
    margin-bottom: var(--sp-4);
  }
  .pick button {
    font: inherit;
    font-size: var(--fs-12);
    color: var(--ink2);
    background: none;
    border: 0;
    border-bottom: 1px solid transparent;
    padding: 2px 4px;
    cursor: pointer;
  }
  .pick button.on {
    color: var(--ink);
    border-bottom-color: var(--ink);
  }
  .tw {
    overflow-x: auto;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-12);
  }
  tr {
    border-bottom: 1px solid var(--line);
  }
  th,
  td {
    padding: 2px 4px;
    white-space: nowrap;
    font-weight: 400;
  }
  thead th {
    color: var(--ink3);
  }
  tr.atm th,
  tr.atm td {
    font-weight: 600;
  }
  .r {
    text-align: right;
  }
  .c {
    text-align: center;
  }
  .note {
    margin: var(--sp-4) 0 0;
  }
</style>
