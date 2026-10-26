<script lang="ts">
  /**
   * P-01 종목 퀵 드로어(§6) — 본문은 §19 ui.symbol_quick.v1 한 번 요청(SymbolQuick, 지연 로드). 동작 단추는 여기.
   * [비교에 담기] = 시장 후보 비교 바구니(P-09, 그 종목의 스캔 행이 있을 때만) · 관심 추가는 자리만(Rust 쓰기 경로 없음 — §22 운영 명령은 제동·해제뿐).
   * 이름은 종목 사전(ui.symbol_dictionary.v1)에서만 찾고, 없으면 코드만 적는다.
   */
  import { demandTopics, desk, lookupSymbol, type LookupResult } from '../../data/client.svelte';
  import { currentError, describeError } from '../../data/protocol';
  import { analysisPath } from '../../nav';
  import { atlasSelection } from '../../pages/atlas/selection.svelte';
  import { untrack } from 'svelte';
  import { runnerRows, topicCutOf } from '../../pages/discover/runnerRows.svelte';
  import { discoverState } from '../../pages/discover/state.svelte';
  import { COMPARE_MAX, rowKey } from '../../pages/discover/view';
  import { router } from '../../router.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import Drawer from '../Drawer.svelte';
  import { overlays, type OverlayEntry } from '../overlay.svelte';
  import { recent } from '../recent.svelte';
  import { tip } from '../tooltip.svelte';
  import { viewport } from '../viewport.svelte';

  /** 폰 머리의 시장 말(코드 'KR' · 'US' 대신 — 원래 코드는 툴팁). */
  const MARKET_WORD: Record<string, string> = { KR: '국장', US: '미장' };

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

  // [비교에 담기] — P-09 바구니는 시장 후보의 러너 후보를 비교한다(행 키 = 시장:러너 후보 id). 드로어가 열린 동안 그 시장 후보
  // 목록을 요구하고, 이 종목의 러너 열린 후보가 있을 때만 담는다(여럿이면 서버 순서의 첫 후보 — 없으면 사유, 비교 행을 지어내지 않는다).
  const discoverTopic = $derived(market === 'KR' ? 'discoverKr' : market === 'US' ? 'discoverUs' : null);
  $effect(() => {
    const topic = discoverTopic;
    return topic ? demandTopics(`p01-compare-${entry.id}`, [topic]) : undefined;
  });
  const discoverEnv = $derived(market === 'KR' ? desk.discoverKr.env : market === 'US' ? desk.discoverUs.env : null);
  // 주제는 최근 200건만 — 잘렸으면 열린 후보 전부(`runnerRows`)에서 찾는다(200건 밖 후보를 '목록에 없음'으로 말하지 않게).
  const needFull = $derived((market === 'KR' || market === 'US') && topicCutOf(discoverEnv, market) !== null);
  $effect(() => {
    if (!needFull || (market !== 'KR' && market !== 'US')) return;
    const m = market;
    return untrack(() => runnerRows.follow(m));
  });
  const runnerRow = $derived(market === 'KR' || market === 'US' ? (runnerRows.rows(market)?.find((r) => r.symbol === code) ?? null) : null);
  const compareKey = $derived(runnerRow && (market === 'KR' || market === 'US') ? rowKey(market, runnerRow) : null);
  const inBasket = $derived(compareKey !== null && discoverState.compare.includes(compareKey));
  const compareBlocked = $derived.by(() => {
    if (discoverTopic === null) return `비교는 국장·미장 후보만 — 시장 ${market}`;
    if (discoverEnv === null) return '시장 후보 목록을 받는 중';
    if (compareKey === null) return '비교는 러너 후보만 — 이 종목은 지금 러너의 열린 후보 목록에 없음';
    if (!inBasket && discoverState.compare.length >= COMPARE_MAX) return `비교 바구니는 최대 ${COMPARE_MAX}종목`;
    return null;
  });

  function toggleCompare() {
    if (compareKey !== null && compareBlocked === null) discoverState.toggleCompare(compareKey);
  }

  function openGraph() {
    overlays.close(entry.id, false);
    // 관계망이 이 종목을 선택하고 그 분야로 카메라를 옮긴다(§21.2).
    if (market === 'KR' || market === 'US') atlasSelection.pick(market, code);
    router.navigate('/brief/graph');
  }
</script>

<Drawer {entry} {title}>
  {#snippet subtitle()}
    <span class="ids">
      <span class="mono">{code}</span>
      {#if viewport.narrow}<span use:tip={market}>{MARKET_WORD[market] ?? market}</span>{:else}<span class="mkt mono">{market}</span>{/if}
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
      <button type="button" class="act" aria-disabled={compareBlocked !== null} aria-pressed={inBasket} use:tip={compareBlocked} onclick={toggleCompare}>
        {inBasket ? '비교에서 빼기' : '비교에 담기'}{discoverState.compare.length ? ` (${discoverState.compare.length}/${COMPARE_MAX})` : ''}
      </button>
      <button type="button" class="act" aria-disabled="true" use:tip={'관심 추가 — 아직 쓰기 경로 없음(운영 명령은 제동·해제뿐, 관심종목 원천이 새 서버에 없음)'}>관심 추가</button>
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
    border-color: var(--ink);
    background: var(--ink);
    color: var(--bg);
  }

  .act[aria-disabled='true'] {
    color: var(--ink3);
    background: transparent;
    border-style: dashed;
  }

  /* 폰 — 단추 넷을 두 칸 두 줄(44px, 한 줄 글자)로: 좁은 폭에서 글자가 두 줄로 접히던 것을 막는다. 동작 · 막힘 사유는 그대로. */
  @media (max-width: 760px) {
    .actions {
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }

    .act {
      height: auto;
      min-height: 44px;
      padding: 0 10px;
      font-size: 15px;
      white-space: nowrap;
      overflow: hidden;
      text-overflow: ellipsis;
    }

    .stage {
      font-size: 15px;
    }
  }
</style>
