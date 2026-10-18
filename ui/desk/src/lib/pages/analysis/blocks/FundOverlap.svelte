<script lang="ts">
  /**
   * 다른 ETF 와 겹침(plan/UI.md §26.3) — 두 번째 ETF 를 종목 검색으로 고르면 `ui.nport_fund_overlap.v1` 를 한 번 묻는다. 가중 겹침
   * (Σ min 비중, 퍼센트) · 개수 겹침(공통 ÷ 적은 쪽 보유 수) · 두 펀드의 보고일 · 공통 상위는 서버 값 그대로. 고른 ETF 는 주소에 남기지 않는다.
   * 펀드가 아닌 종목을 고르면 서버의 까닭(펀드 아님 · 보고 없음)을 그대로 보인다 — 검색은 종류를 거르지 않는다.
   */
  import { searchSymbols } from '../../../data/client.svelte';
  import type { SymbolRef } from '../../../data/contracts';
  import type { InstrumentRequest } from '../../../data/instrument';
  import { describeError } from '../../../data/protocol';
  import { analysisPath } from '../../../nav';
  import { router } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import ErrorState from '../../../widgets/state/ErrorState.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { measuredWhy, pctText, ratioPctText, tipOf } from '../nportView';
  import { InstrumentQuery } from '../query.svelte';

  let { market, symbol }: { market: 'US'; symbol: string } = $props();

  type OverlapReq = Extract<InstrumentRequest, { kind: 'fundOverlap' }>;
  const query = new InstrumentQuery<OverlapReq>();
  let other = $state<SymbolRef | null>(null);
  let q = $state('');
  let hits = $state<SymbolRef[]>([]);
  let searchError = $state<string | null>(null);
  let timer: ReturnType<typeof setTimeout> | null = null;

  const req = $derived<OverlapReq | null>(other ? { kind: 'fundOverlap', market, symbol, other: other.code, top: 25 } : null);
  $effect(() => query.set(req));

  // 검색어가 바뀌면 잠깐 뒤 미장 종목만(다른 시장의 같은 코드를 고르지 않게).
  $effect(() => {
    const term = q.trim();
    hits = [];
    searchError = null;
    if (timer !== null) clearTimeout(timer);
    if (!term) return;
    timer = setTimeout(() => {
      searchSymbols(term, 8).then((result) => {
        if (result === null || term !== q.trim()) return;
        if (result.kind === 'error') searchError = describeError(result.error);
        else hits = result.env.data.results.filter((r) => r.analysis_market === 'US' && r.code !== symbol);
      });
    }, 180);
    return () => {
      if (timer !== null) clearTimeout(timer);
    };
  });

  function pick(r: SymbolRef) {
    other = r;
    q = '';
  }

  const d = $derived(query.state.env?.data ?? null);
</script>

<div class="ov">
  <h4>다른 ETF 와 겹침</h4>
  <div class="pick">
    <label class="search">
      <span class="sr">비교할 ETF</span>
      <input type="search" placeholder="비교할 ETF(이름 · 티커)" bind:value={q} autocomplete="off" />
    </label>
    {#if other}
      <span class="chosen">{other.name ?? other.code} <span class="mono dim">{other.code}</span></span>
      <button type="button" class="clear" onclick={() => (other = null)}>지우기</button>
    {/if}
    {#if q.trim()}
      <ul class="hits">
        {#each hits as h (h.code)}
          <li><button type="button" onclick={() => pick(h)}>{h.name ?? h.code} <span class="mono dim">{h.code}</span></button></li>
        {:else}
          <li class="dim">{searchError ?? '미장 종목 중 맞는 것 없음'}</li>
        {/each}
      </ul>
    {/if}
  </div>

  {#if req}
    {#if query.state.error && !query.state.env}
      <ErrorState error={query.state.error} pending={query.state.pending} onretry={() => req && query.reload(req)} />
    {:else if !d}
      <SkLines lines={3} label="겹침" since={query.state.since} />
    {:else}
      {@const wWhy = measuredWhy(d.weighted_overlap_pct)}
      {@const cWhy = measuredWhy(d.count_overlap)}
      <p class="line">
        <span use:tip={'공통 보유 종목마다 두 ETF 비중 중 작은 쪽의 합(순자산 대비 %, 매수 보유만 — 서버 값)'}>가중 겹침 <b>{d.weighted_overlap_pct.value ? pctText(d.weighted_overlap_pct.value) : '—'}</b></span>
        · <span use:tip={'공통 보유 수 ÷ 두 ETF 중 적은 쪽 보유 수(서버 값)'}>개수 겹침 <b>{ratioPctText(d.count_overlap, 1)}</b></span>
        · 공통 {d.common_n.toLocaleString('ko-KR')}종목
        {#if wWhy}<span class="dim" use:tip={wWhy.tip}> — {wWhy.text}</span>{:else if cWhy}<span class="dim" use:tip={cWhy.tip}> — {cWhy.text}</span>{/if}
      </p>
      <p class="dim">
        <span use:tip={d.a.report_blank_reason}>{d.a.ticker ?? d.a.fund_instrument_id} {d.a.report ? `${d.a.report.report_date} 보고 · 매수 보유 ${d.a.long_holdings_n.toLocaleString('ko-KR')}종목` : '보고 없음'}</span>
        · <span use:tip={d.b.report_blank_reason}>{d.b.ticker ?? d.b.fund_instrument_id} {d.b.report ? `${d.b.report.report_date} 보고 · 매수 보유 ${d.b.long_holdings_n.toLocaleString('ko-KR')}종목` : '보고 없음'}</span>
        {#if d.a.report && d.b.report && d.a.report.report_date !== d.b.report.report_date}— 두 보고일이 다르다{/if}
      </p>
      {#if d.common.length}
        <div class="tbl-wrap">
          <table class="tbl">
            <thead><tr><th>공통 종목</th><th class="num">{d.a.ticker ?? 'A'} 비중</th><th class="num">{d.b.ticker ?? 'B'} 비중</th></tr></thead>
            <tbody>
              {#each d.common as c (c.key)}
                <tr>
                  <td>
                    {#if c.ticker}<a href={router.href(analysisPath('US', c.ticker))}>{c.issuer_name ?? c.ticker}</a> <span class="mono dim">{c.ticker}</span>{:else}<span use:tip={tipOf(c.key, c.ticker_blank_reason, c.issuer_name_blank_reason)}>{c.issuer_name ?? '이름 없는 발행사'}</span>{/if}
                  </td>
                  <td class="num tnum">{pctText(c.weight_a)}</td>
                  <td class="num tnum">{pctText(c.weight_b)}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    {/if}
  {:else}
    <p class="dim">비교할 ETF 를 고르면 두 ETF 의 최신 보고로 겹침을 본다.</p>
  {/if}
</div>

<style>
  .ov {
    display: grid;
    gap: 6px;
    min-width: 0;
  }

  h4 {
    margin: 0;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink);
  }

  p {
    margin: 0;
  }

  .line {
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  b {
    font-weight: 600;
    color: var(--ink);
  }

  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .pick {
    position: relative;
    display: flex;
    flex-wrap: wrap;
    gap: 6px 10px;
    align-items: center;
  }

  .search input {
    width: min(260px, 100%);
    font: inherit;
    font-size: var(--fs-13);
    padding: 3px 8px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    background: var(--bg);
    color: var(--ink);
  }

  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
  }

  .chosen {
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .clear {
    font-size: var(--fs-12);
    color: var(--ink3);
    background: none;
    border: 0;
    cursor: pointer;
    text-decoration: underline;
  }

  .hits {
    position: absolute;
    top: 100%;
    left: 0;
    z-index: 6;
    min-width: 260px;
    margin: 2px 0 0;
    padding: 4px 0;
    list-style: none;
    background: var(--bg);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
  }

  .hits li {
    padding: 2px 8px;
  }

  .hits button {
    width: 100%;
    text-align: left;
    font: inherit;
    font-size: var(--fs-13);
    background: none;
    border: 0;
    color: var(--ink);
    cursor: pointer;
  }

  .mono {
    font-family: var(--f-mono);
  }

  .tbl-wrap {
    overflow-x: auto;
    min-width: 0;
  }

  .tbl {
    border-collapse: collapse;
    font-size: var(--fs-13);
  }

  .tbl th,
  .tbl td {
    padding: 3px 12px 3px 0;
    border-bottom: 1px solid var(--line);
    text-align: left;
  }

  .tbl th {
    font-weight: 400;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .num {
    text-align: right;
  }

  .tnum {
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
</style>
