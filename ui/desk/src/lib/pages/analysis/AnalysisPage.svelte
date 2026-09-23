<script lang="ts">
  /**
   * 종목분석 페이지 — 단계 0 자리표시. 시장은 주소(= 검색 결과의 analysis_market)가 정하고 UI 는 추정하지 않는다.
   * 종목 이름은 Worker 의 종목 사전(ui.symbol_dictionary.v1)에서만 찾는다. 없으면 없다고 적는다.
   */
  import type { DictionaryEntry } from '../../data/contracts';
  import { desk, lookupSymbol, type LookupResult } from '../../data/client.svelte';
  import { currentError, describeError } from '../../data/protocol';
  import { analysisPath, pageDef } from '../../nav';
  import { router } from '../../router.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { recent } from '../../shell/recent.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import PageFrame from '../PageFrame.svelte';
  import Placeholder from '../Placeholder.svelte';
  import { ANALYSIS } from './spec';

  let { tab, market, symbol }: { tab: string; market: string | null; symbol: string | null } = $props();

  const spec = $derived(ANALYSIS[tab]);
  /** 사전의 다른 이름 — 한글명(`name_ko`, 이름과 다를 때만 옴) 또는 이름과 다른 영문명. */
  function altName(r: DictionaryEntry): string | null {
    return r.name_ko ?? (r.name_en !== null && r.name_en !== r.name ? r.name_en : null);
  }

  /** 사전 스냅샷 id 만 구독한다 — 사전 상태의 다른 변화(받는 중·재검증)에는 다시 찾지 않아 이름이 깜빡이지 않는다. */
  const dictId = $derived(desk.dictionary.env?.snapshot_id ?? null);
  let lookup = $state<LookupResult | 'pending'>('pending');
  let lookedUp = '';

  $effect(() => {
    const m = market;
    const s = symbol;
    void dictId;
    if (!m || !s) return;
    let live = true;
    const key = `${m}/${s}`;
    // 종목이 바뀔 때만 골격으로 — 같은 종목의 사전 갱신이면 새 결과가 올 때까지 이전 이름을 둔다.
    if (key !== lookedUp) lookup = 'pending';
    lookedUp = key;
    lookupSymbol(m, s).then((found) => {
      if (live) lookup = found;
    });
    return () => {
      live = false;
    };
  });

  const ref = $derived(lookup === 'pending' ? 'pending' : lookup.ref);
  /** 사전을 못 받아 찾지 못함(없는 종목과 구별) — 재시도 중에도 직전 실패를 보인다. */
  const dictFailure = $derived.by(() => {
    if (lookup === 'pending' || lookup.dictionary === 'ready') return null;
    const error = currentError(desk.dictionary);
    return error ? `사전 조회 실패 — ${describeError(error)}` : '사전 조회 실패 — 사전을 아직 받지 못함';
  });

  const recentSymbols = $derived(recent.symbols());

  function tabHref(t: string): string | null {
    return market && symbol ? analysisPath(market, symbol, t) : null;
  }
</script>

<PageFrame page="analysis" {tab} {tabHref}>
  {#snippet lead()}
    {#if market && symbol}
      <!-- 이름 줄과 식별 줄을 나눠, 사전 조회로 이름 폭이 바뀌어도 다른 요소가 움직이지 않게 한다(§4.6 레이아웃 이동 0). -->
      <div class="sym" aria-label="선택한 종목">
        <p class="name-line">
          {#if ref === 'pending'}
            <Skeleton width="180px" height="26px" />
          {:else if ref}
            <span class="name">{ref.name ?? ref.code}</span>
          {:else}
            <span class="name missing">{symbol}</span>
          {/if}
        </p>
        <p class="id-line">
          <span class="code mono">{symbol}</span>
          <span class="mkt mono">{market}</span>
          {#if ref !== 'pending' && ref && ref.market}<span class="exch">{ref.market}</span>{/if}
          {#if ref !== 'pending' && ref && altName(ref)}<span class="alt">{altName(ref)}</span>{/if}
          {#if ref === null}
            <span class="note">{dictFailure ?? '종목 사전에 없음'}</span>
          {/if}
        </p>
      </div>
    {/if}
  {/snippet}

  {#if market && symbol}
    <Placeholder {spec} pageQuestion={pageDef('analysis').question} />
  {:else}
    <div class="choose">
      <p class="lead-q">어느 종목을 볼까요? 시장은 종목 데이터가 정합니다.</p>
      <button type="button" class="open" onclick={() => overlays.open('modal', { type: 'palette' })}>
        종목 검색 열기 <kbd>/</kbd>
      </button>
      {#if recentSymbols.length}
        <div class="recent">
          <h2>최근 본 종목</h2>
          <ul>
            {#each recentSymbols as r (r.analysis_market + r.code)}
              <li>
                <a href={router.href(analysisPath(r.analysis_market, r.code))}>
                  <span class="r-name">{r.name ?? r.code}</span>
                  <span class="mono r-code">{r.code}</span>
                  <span class="mono r-mkt">{r.analysis_market}</span>
                </a>
              </li>
            {/each}
          </ul>
        </div>
      {/if}
      <p class="stage-note">종목분석 9탭은 단계 3에서 연결됩니다(국장·미장 모두).</p>
    </div>
  {/if}
</PageFrame>

<style>
  .sym {
    display: grid;
    gap: 4px;
  }

  .name-line {
    display: flex;
    align-items: center;
    height: 26px;
    min-width: 0;
  }

  .id-line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 12px;
    min-height: 22px;
  }

  .name {
    font-size: var(--fs-20);
    line-height: 26px;
    font-weight: 600;
    color: var(--ink);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .name.missing {
    color: var(--ink2);
  }

  .code,
  .mkt {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .mkt {
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    padding: 1px 6px;
  }

  .exch {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .alt {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .note {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .choose {
    display: grid;
    justify-items: start;
    gap: var(--sp-16);
    max-width: 72ch;
  }

  .lead-q {
    font-size: var(--fs-18);
    color: var(--ink);
  }

  .open {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding: 8px 12px;
    border: 1px solid var(--line2);
    border-radius: var(--r-panel);
    background: var(--s1);
    color: var(--ink);
    transition: background var(--dur-hover) var(--ease);
  }

  .open:hover {
    background: var(--s2);
  }

  .recent {
    display: grid;
    gap: var(--sp-8);
    width: 100%;
  }

  h2 {
    font-size: var(--fs-14);
    font-weight: 500;
    color: var(--ink3);
  }

  .recent ul {
    display: grid;
    border-top: 1px solid var(--line);
  }

  .recent a {
    display: flex;
    align-items: baseline;
    gap: 12px;
    min-height: var(--row-h);
    padding: 8px 4px;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  .recent a:hover {
    background: var(--s1);
  }

  .r-name {
    color: var(--ink);
    font-weight: 500;
  }

  .r-code,
  .r-mkt {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .stage-note {
    font-size: var(--fs-14);
    color: var(--ink3);
  }
</style>
