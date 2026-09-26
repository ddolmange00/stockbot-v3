<script lang="ts">
  /**
   * P-01 종목 퀵 드로어(§6) — 본문은 §19 ui.symbol_quick.v1 한 번 요청(SymbolQuick, 지연 로드). 동작 단추는 여기.
   * 비교(P-09 — 단계 4)·관심 추가(P-11 — 명령 계약 뒤)는 자리만.
   * 이름은 종목 사전(ui.symbol_dictionary.v1)에서만 찾고, 없으면 코드만 적는다.
   */
  import { desk, lookupSymbol, type LookupResult } from '../../data/client.svelte';
  import { currentError, describeError } from '../../data/protocol';
  import { analysisPath } from '../../nav';
  import { router } from '../../router.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import Drawer from '../Drawer.svelte';
  import { overlays, type OverlayEntry } from '../overlay.svelte';
  import { recent } from '../recent.svelte';
  import { tip } from '../tooltip.svelte';

  let { entry, market, code }: { entry: OverlayEntry; market: string; code: string } = $props();

  /** 사전 스냅샷 id 만 구독한다(사전 상태의 다른 변화로 다시 찾지 않음 — 깜빡임 방지). */
  const dictId = $derived(desk.dictionary.env?.snapshot_id ?? null);
  let lookup = $state<LookupResult | 'pending'>('pending');
  let lookedUp = '';

  $effect(() => {
    const m = market;
    const c = code;
    void dictId;
    let live = true;
    const key = `${m}/${c}`;
    if (key !== lookedUp) lookup = 'pending';
    lookedUp = key;
    lookupSymbol(m, c).then((found) => {
      if (live) lookup = found;
    });
    return () => {
      live = false;
    };
  });

  const ref = $derived(lookup === 'pending' ? 'pending' : lookup.ref);
  const dictFailure = $derived.by(() => {
    if (lookup === 'pending' || lookup.dictionary === 'ready') return null;
    const error = currentError(desk.dictionary);
    return error ? `사전 조회 실패 — ${describeError(error)}` : '사전 조회 실패 — 사전을 아직 받지 못함';
  });
  const title = $derived(ref !== 'pending' && ref?.name ? ref.name : code);

  function openAnalysis() {
    if (ref && ref !== 'pending' && ref.analysis_market) {
      recent.addSymbol({ ...ref, analysis_market: ref.analysis_market });
    }
    overlays.close(entry.id, false);
    router.navigate(analysisPath(market, code));
  }

  // §19 본문(ui.symbol_quick.v1 · 미니 차트)은 처음 열 때 받는다 — 셸 첫 청크에 차트 코드가 섞이지 않게.
  let quick: Promise<typeof import('./SymbolQuick.svelte')> | null = null;
  const quickModule = () => (quick ??= import('./SymbolQuick.svelte'));

  function openGraph() {
    overlays.close(entry.id, false);
    router.navigate('/atlas/graph');
  }
</script>

<Drawer {entry} {title}>
  {#snippet subtitle()}
    <span class="ids">
      <span class="mono">{code}</span>
      <span class="mkt mono">{market}</span>
      {#if ref === 'pending'}
        <Skeleton width="72px" height="12px" />
      {:else if ref?.market}
        <span>{ref.market}</span>
      {:else if ref === null}
        <span class="dim">{dictFailure ?? '종목 사전에 없음'}</span>
      {/if}
    </span>
  {/snippet}

  {#if market === 'KR' || market === 'US'}
    {#await quickModule() then m}
      <m.default {market} {code} />
    {:catch e}
      <p class="stage">P-01 본문을 불러오지 못했습니다 — {e instanceof Error ? e.message : String(e)}</p>
    {/await}
  {:else}
    <p class="stage">시장 {market} — 종목 퀵 조회는 국장(KR)·미장(US)만</p>
  {/if}

  {#snippet footer()}
    <div class="actions">
      <button type="button" class="act primary" onclick={openAnalysis}>종목분석 열기</button>
      <button type="button" class="act" onclick={openGraph}>관계망에서 보기</button>
      <button type="button" class="act" aria-disabled="true" use:tip={'비교 모달 P-09 는 단계 4에서 연결'}>비교에 담기</button>
      <button type="button" class="act" aria-disabled="true" use:tip={'운영 명령 계약 대기 — P-11(단계 8) 전에는 쓰기 없음'}>관심 추가</button>
    </div>
  {/snippet}
</Drawer>

<style>
  .ids {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 10px;
  }

  .mkt {
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    padding: 0 6px;
  }

  .dim {
    color: var(--ink3);
  }

  .stage {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 10px;
    font-size: var(--fs-14);
    color: var(--ink2);
    margin-bottom: 16px;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .act {
    height: 34px;
    padding: 0 12px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    background: var(--s1);
    color: var(--ink);
    font-size: var(--fs-14);
    transition: background var(--dur-hover) var(--ease);
  }

  .act:hover {
    background: var(--s2);
  }

  .act.primary {
    border-color: var(--accent);
  }

  .act[aria-disabled='true'] {
    color: var(--ink3);
    background: transparent;
    border-style: dashed;
  }
</style>
