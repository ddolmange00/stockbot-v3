<script lang="ts">
  /**
   * 섹터 탭(정민님 10-19 — 수급·주주에서 분리): 맨 위 한 줄 = 서버 값으로 쓴 이 종목의 자리(섹터 · 업종 · 섹터 안 시총 순위 · 러너 섹터 순위 ·
   * RS · 백분위 · 띠), 왼쪽 = 러너 섹터 상대강도 막대(`SectorRsBars`), 오른쪽 = 지도·자료실 관계망과 **같은 카드**(`InfoCard`)를 이 종목으로:
   * 시총·비중·52주 위치 · 상대강도(수익률 · 분야·섹터·시장 대비 · 섹터 안 자리) · 1단 판정 요약 · 연결(같은 분야 선두·강한/약한 · 동일 발행사 ·
   * 대응 분야). 그래프 그림은 관계망 정본 한 곳(브리핑 › 시장 지도 안) — 여기서는 [관계망에서 보기]로 그 종목을 가운데에 둔 채 연다.
   * 카드 안 목록을 누르면 이 칸의 선택만 바뀐다(관계망과 같음). 값은 서버 `ui.sector_graph.v1` 그대로.
   * 폰(≤ 760px, 2026-10-26 — 카드의 상대강도 표가 종목분석 절의 "표는 내용 폭" 규칙을 받아 오른쪽 60세션 열이 잘리던 것): 카드 안 표는
   * 칸 폭에 맞추고(칸 글은 접힘), 고르기 단추는 누르는 높이 44px. 카드 몸(InfoCard)은 지도 · 자료실 관계망과 한 부품이라 고치지 않는다.
   */
  import type { AtlasMarket, SectorGraphData } from '../../../data/atlas';
  import { demandTopics, desk } from '../../../data/client.svelte';
  import type { RuntimeMarket } from '../../../data/runtime';
  import { analysisPath, mapFocusPath } from '../../../nav';
  import Segmented from '../../../widgets/Segmented.svelte';
  import { router } from '../../../router.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import ErrorState from '../../../widgets/state/ErrorState.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { buildWorld, toKey, toSel, type ColorBasis, type Selection } from '../../atlas/constellation';
  import InfoCard from '../../atlas/InfoCard.svelte';
  import { bandText, rsText } from '../../atlas/runnerView';
  import SectorRsBars from './SectorRsBars.svelte';
  import { viewport } from '../../../shell/viewport.svelte';

  let {
    market,
    symbol,
    place = null,
  }: {
    market: RuntimeMarket;
    symbol: string;
    /** 머리 · 관계 응답의 이 종목 분류와 섹터 안 시총 순위(서버 값 — 이름은 백엔드 한국어 이름, 없으면 원문). */
    place?: { sector: string | null; sectorName: string | null; industry: string | null; rank: number | null; of: number | null } | null;
  } = $props();

  $effect(() => demandTopics('analysis-sector-place', ['atlasGraphKr', 'atlasGraphUs']));
  const kr = $derived<SectorGraphData | null>(desk.atlasGraphKr.env?.data ?? null);
  const us = $derived<SectorGraphData | null>(desk.atlasGraphUs.env?.data ?? null);
  const mine = $derived(market === 'KR' ? desk.atlasGraphKr : desk.atlasGraphUs);
  const mineDoc = $derived(market === 'KR' ? kr : us);
  /**
   * 섹터 안 자리는 두 시장 문서를 다 쓴다 — 값 없이 실패한 쪽(이 종목 시장 먼저)의 오류를 뼈대로 숨기지 않는다
   * (2026-11-01: 국장 문서가 '형식 불일치'로 실패하자 미장 종목의 이 칸이 뼈대만 끝없이 — DESK-1101 P0-2).
   */
  const failedDoc = $derived([mine, market === 'KR' ? desk.atlasGraphUs : desk.atlasGraphKr].find((s) => s.kind === 'error' && !s.env) ?? null);
  const world = $derived(buildWorld(kr, us, 'both', viewport.aspect));
  const code = $derived(market === 'US' ? symbol.toUpperCase() : symbol);
  const home = $derived<Selection>(toSel(world, { kind: 'node', market: market as AtlasMarket, code }));

  let window = $state(20);
  let basis = $state<ColorBasis>('sector');
  /** 카드 안에서 고른 것(없으면 이 종목). 종목이 바뀌면 이 종목으로. */
  let picked = $state<{ for: string; sel: Selection } | null>(null);
  const selection = $derived<Selection>(picked && picked.for === `${market}:${code}` ? picked.sel : home);

  /** 러너 섹터 단면에서 이 종목 섹터의 줄(분류 원문이 같을 때만). */
  const myRow = $derived(
    place?.sector && mineDoc?.rs_runner?.status === 'READY' ? (mineDoc.rs_runner.sectors.find((r) => r.sector === place?.sector) ?? null) : null,
  );
  /** 맨 위 한 줄 — 서버 값만 잇는다(판정 · 문장을 만들지 않는다). */
  const finding = $derived.by(() => {
    const parts: string[] = [];
    const name = place?.sectorName ?? place?.sector ?? null;
    if (name) parts.push(place?.industry ? `${name} · ${place.industry}` : name);
    if (place?.rank !== null && place?.rank !== undefined) parts.push(`섹터 안 시총 ${place.rank}/${place.of ?? '—'}위`);
    if (myRow) {
      const band = bandText(myRow);
      parts.push(`러너 섹터 ${myRow.rank}/${myRow.n_sectors}위 · RS ${rsText(myRow.rs_pct)}${myRow.pctile === null ? '' : ` · 백분위 ${myRow.pctile.toFixed(0)}`}${band ? ` · ${band}` : ''}`);
    }
    return parts.length ? parts.join(' · ') : null;
  });

  function lookInGraph(sel: Selection) {
    // 관계망 = 시장 지도 안(2026-11-03 — 관계망 탭을 지도 안으로): 종목이면 그 종목을 가운데에 둔 관계망(`?focus=`), 분야면 흐름 지도의
    // 그 분야 단계(관계망은 종목 하나를 가운데에 둔다), 그 밖(섹터 묶음 · 선택 없음)은 이 종목의 관계망.
    const key = toKey(world, sel);
    if (key?.kind === 'node') {
      router.navigate(mapFocusPath(key.market, key.code));
      return;
    }
    if (key?.kind === 'field') {
      const name = world.fields.find((f) => f.market === key.market && f.id === key.id)?.name ?? null;
      router.navigate(`/brief/map/${key.market}${name ? `/${encodeURIComponent(name)}` : ''}?view=flow`);
      return;
    }
    router.navigate(mapFocusPath(market as AtlasMarket, code));
  }
</script>

{#if finding}<h3 class="finding">{finding}</h3>{/if}
<div class="two">
<section class="rs" aria-label="러너 섹터 상대강도">
  <h4 class="sub">섹터 상대강도</h4>
  {#if mineDoc?.rs_runner}
    <SectorRsBars block={mineDoc.rs_runner} mine={place?.sector ?? null} />
  {:else if mine.kind === 'error' && !mine.env}
    <ErrorState error={mine.error} retryAt={mine.retryAt} pending={false} />
  {:else if !mineDoc}
    <SkLines lines={6} label="섹터 상대강도" />
  {/if}
</section>
<section class="me" aria-label="이 종목의 섹터 안 자리">
  <h4 class="sub">섹터 안 자리</h4>
{#if !kr || !us}
  {#if failedDoc?.kind === 'error'}
    <ErrorState error={failedDoc.error} retryAt={failedDoc.retryAt} pending={false} />
  {:else}
    <SkLines lines={6} label="섹터 안 자리" />
  {/if}
{:else if home === null}
  <p class="note">이 종목은 관계망에 없습니다 — 생산자가 업종을 분류하지 않았거나 지도 명부 밖(분류 없는 종목은 어느 분야에도 잇지 않음).</p>
{:else}
  <div class="controls">
    <Segmented label="상대강도 창" options={[{ id: '20', label: '20세션' }, { id: '60', label: '60세션' }]} value={String(window)} onchange={(w) => (window = Number(w))} />
    <Segmented label="비교 기준" options={[{ id: 'sector', label: '섹터 대비' }, { id: 'field', label: '분야 대비' }]} value={basis} onchange={(b) => (basis = b as ColorBasis)} />
    <button type="button" class="look" onclick={() => lookInGraph(selection ?? home)}>관계망에서 보기 →</button>
  </div>
  <div class="card">
    <InfoCard
      {world}
      {selection}
      {window}
      {basis}
      onselect={(sel) => (picked = { for: `${market}:${code}`, sel })}
      onlook={lookInGraph}
      onopen={(m, c) => router.navigate(analysisPath(m, c))}
      onquick={(m, c, el) => overlays.open('drawer', { type: 'symbol', market: m, code: c }, { returnFocus: el })}
      onclose={() => (picked = null)}
    />
  </div>
{/if}
</section>
</div>

<style>
  .finding {
    margin: 0 0 12px;
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
    text-wrap: balance;
  }

  .two {
    display: grid;
    grid-template-columns: minmax(0, 0.8fr) minmax(0, 1.2fr);
    gap: 0 var(--gutter, 32px);
    align-items: start;
  }

  @media (max-width: 1100px) {
    .two {
      grid-template-columns: minmax(0, 1fr);
      gap: 20px;
    }
  }

  .rs,
  .me {
    min-width: 0;
  }

  .sub {
    margin: 0 0 8px;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink2);
  }

  .note {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .controls {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 14px;
    margin: 6px 0 10px;
  }

  .look {
    font-size: var(--fs-13);
    color: var(--ink2);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .look:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  .card {
    min-width: 0;
    overflow-x: auto;
  }

  @media (max-width: 760px) {
    .finding {
      font-size: 16px;
    }

    .sub,
    .note,
    .look {
      font-size: 14px;
    }

    .look {
      min-height: 44px;
    }

    .controls {
      gap: 8px 12px;
    }

    /* 종목분석 절의 표 규칙(width: max-content)보다 앞서게 — 카드 표는 칸 폭에 맞춰 접는다. */
    .me .card :global(table) {
      width: 100%;
      table-layout: fixed;
    }

    .me .card :global(th),
    .me .card :global(td) {
      white-space: normal;
      overflow-wrap: anywhere;
      font-size: 13px;
    }
  }
</style>
