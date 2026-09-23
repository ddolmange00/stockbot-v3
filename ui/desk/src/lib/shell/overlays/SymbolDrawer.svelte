<script lang="ts">
  /**
   * P-01 종목 퀵 드로어 — 단계 3에서 ui.symbol_quick.v1 로 채운다. 지금은 빈 드로어 + 계획 내용·동작 자리.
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

  <p class="stage"><span class="chip">단계 3에서 연결</span> P-01 종목 퀵 드로어 — ui.symbol_quick.v1 한 번 요청(목표 20KB 이내)</p>
  <ol class="plan">
    <li><b>① 머리</b> 한글명·코드·거래소·섹터 칩·현재가·등락·세션·as-of</li>
    <li><b>② 미니 차트</b> 60일 + 봇 레벨</li>
    <li><b>③ 봇 좌표</b> 후보 등급·시나리오 상태·보유 여부·오늘 최근 이벤트 1</li>
    <li><b>④ 해석 3줄</b> 최신 핵심 공시 4단 또는 지평 점수</li>
    <li><b>⑤ 최근 이벤트 3</b></li>
    <li><b>⑥ 관계 상위 3</b></li>
  </ol>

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

  .chip {
    font-size: var(--fs-12);
    color: var(--accent);
    background: var(--accent-soft);
    border-radius: var(--r-chip);
    padding: 4px 8px;
  }

  .plan {
    display: grid;
    gap: 0;
    border-top: 1px solid var(--line);
  }

  .plan li {
    padding: 10px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .plan b {
    font-weight: 600;
    color: var(--ink);
    margin-right: 8px;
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
