<script lang="ts">
  /**
   * D2 후보 표 — 가상 스크롤(§13 단계 4 "218·25행 가상 스크롤 16ms 이내"): 행 높이 고정 60px, 보이는 행 + 위아래 8행만 그린다.
   * 스크롤 처리는 rAF 한 번으로 묶고(스크롤 이벤트마다 다시 그리지 않음), 행은 키로 재사용한다.
   * 열: 순위 · 종목 · 등급 · 점수 3축 · 스캔 전략 → 유력 진입 전략 · 핵심 레벨 · 현재가 · 봇 상태 · ♥ · 비교.
   * 값은 서버 행 그대로 — 거리·손익·새 점수를 만들지 않는다. 표 순서도 서버 순서(거르기만 된 채).
   * 키보드: 표에 포커스 → ↑↓ 또는 J·K 로 행 이동, Enter = P-01, Space = 비교 담기.
   */
  import type { DiscoverMarket, ScanRow } from '../../data/discover';
  import { bpText } from '../../data/valuation';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Term from '../../widgets/Term.svelte';
  import { COMPARE_MAX, priceText, primaryRunner, rowKey, scoreText, scrollToRow, virtualWindow } from './view';

  let {
    rows,
    market,
    compare,
    runnerKnown,
    onopen,
    oncompare,
  }: {
    rows: readonly ScanRow[];
    market: DiscoverMarket;
    compare: readonly string[];
    /** 러너 원천을 읽었는가 — false 면 봇 상태 칸은 "모름"(러너 후보 아님과 다르다). */
    runnerKnown: boolean;
    onopen: (row: ScanRow, el: HTMLElement) => void;
    oncompare: (row: ScanRow) => void;
  } = $props();

  const ROW = 60;
  const OVERSCAN = 8;

  let viewport = $state<HTMLDivElement | null>(null);
  let scrollTop = $state(0);
  let height = $state(600);
  let active = $state(0);
  let frame = 0;

  const win = $derived(virtualWindow(scrollTop, height, ROW, rows.length, OVERSCAN));
  const slice = $derived(rows.slice(win.start, win.end));

  function onScroll() {
    if (frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      if (viewport) scrollTop = viewport.scrollTop;
    });
  }

  $effect(() => () => {
    if (frame) cancelAnimationFrame(frame);
  });

  // 행 수가 줄면(거르기) 활성 행을 안에 둔다.
  $effect(() => {
    if (active >= rows.length) active = Math.max(0, rows.length - 1);
  });

  function move(to: number) {
    if (rows.length === 0 || !viewport) return;
    active = Math.min(rows.length - 1, Math.max(0, to));
    viewport.scrollTop = scrollToRow(viewport.scrollTop, height - 36, ROW, active);
  }

  function onKey(event: KeyboardEvent) {
    if (event.target !== viewport) return;
    const k = event.key;
    if (k === 'ArrowDown' || k === 'j' || k === 'J') {
      event.preventDefault();
      move(active + 1);
    } else if (k === 'ArrowUp' || k === 'k' || k === 'K') {
      event.preventDefault();
      move(active - 1);
    } else if (k === 'Home') {
      event.preventDefault();
      move(0);
    } else if (k === 'End') {
      event.preventDefault();
      move(rows.length - 1);
    } else if (k === 'Enter' && rows[active]) {
      event.preventDefault();
      onopen(rows[active], viewport!);
    } else if (k === ' ' && rows[active]) {
      event.preventDefault();
      oncompare(rows[active]);
    }
  }

  function runnerTip(row: ScanRow): string | null {
    const r = row.runner;
    if (r === null) return '러너 원천을 읽지 못함 — 러너가 이 종목을 들고 있는지 모름';
    if (r.length === 0) return '러너(Rust)의 열린 후보에 이 종목이 없음';
    return r
      .map((x) => {
        const mark = x.current?.price ? ` · 러너 기준가 ${x.current.price}${x.current.status === 'STALE' ? '(낡음)' : ''}` : '';
        const entry = x.distance?.entry?.distance_bp !== null && x.distance?.entry ? ` · 진입까지 ${bpText(x.distance.entry.distance_bp)}` : '';
        return `${x.candidate_id}${x.last_why_not ? ` · 마지막 미진입 ${x.last_why_not}` : ''}${mark}${entry}`;
      })
      .join('\n');
  }

  function levelTip(row: ScanRow): string | null {
    const parts: string[] = [];
    if (row.do_not_chase_above !== null) parts.push(`추격 금지선 ${priceText(row.do_not_chase_above, market)}`);
    if (row.level_distance_atr !== null) parts.push(`가까운 레벨까지 ${row.level_distance_atr.toFixed(2)} ATR(스캔 시점)`);
    if (row.key_levels?.prior_close != null) parts.push(`전일 종가 ${priceText(row.key_levels.prior_close, market)}`);
    return parts.length ? parts.join(' · ') : null;
  }

  function priceTip(row: ScanRow): string | null {
    const parts: string[] = [];
    if (row.current_price_asof) parts.push(`현재가 기준 ${kstStamp(row.current_price_asof, now.minute)}`);
    const ref = row.reference_price;
    if (ref.value !== null) parts.push(`${ref.basis === 'SCAN_PRICE' ? '스캔 가격' : '스캔 때 가격'} ${priceText(ref.value, market)}${ref.as_of ? ` · ${kstStamp(ref.as_of, now.minute)}` : ''}`);
    if (row.blank_reason) parts.push(row.blank_reason);
    return parts.length ? parts.join('\n') : null;
  }

  function supported(row: ScanRow): string[] {
    return (row.match?.outcomes ?? []).filter((o) => o.status === 'SUPPORTED' && o.playbook).map((o) => o.playbook as string);
  }
</script>

<div class="wrap">
  <div
    class="viewport"
    bind:this={viewport}
    bind:clientHeight={height}
    onscroll={onScroll}
    onkeydown={onKey}
    tabindex="0"
    role="grid"
    aria-rowcount={rows.length + 1}
    aria-label="후보 표 — 화살표·J·K 로 행 이동, Enter 종목 퀵 드로어, Space 비교 담기"
    aria-activedescendant={rows[active] ? `cand-${market}-${active}` : undefined}
  >
    <div class="head" role="row" aria-rowindex={1}>
      <span role="columnheader" class="c-rank">순위</span>
      <span role="columnheader">종목</span>
      <span role="columnheader">등급</span>
      <span role="columnheader" use:tip={'맥락 · 스윙 · 장중 — 생산자 점수 그대로(0–100)'}>점수 3축</span>
      <span role="columnheader">스캔 전략 → 유력 진입</span>
      <span role="columnheader">핵심 레벨</span>
      <span role="columnheader" class="num">현재가</span>
      <span role="columnheader">봇 상태</span>
      <span role="columnheader" class="c-heart" aria-label="관심종목">♥</span>
      <span role="columnheader" class="c-cmp">비교</span>
    </div>
    <div class="body" style:height="{win.total}px">
      <div class="slice" style:transform="translateY({win.offset}px)">
        {#each slice as row, i (rowKey(row))}
          {@const index = win.start + i}
          {@const key = rowKey(row)}
          {@const r = primaryRunner(row.runner)}
          {@const picked = compare.includes(key)}
          <div class="row" class:active={index === active} class:stale={row.current_price_stale === true} role="row" aria-rowindex={index + 2} id="cand-{market}-{index}">
            <span role="gridcell" class="c-rank tnum">{row.display_rank ?? row.rank ?? '—'}</span>
            <span role="gridcell" class="c-name">
              <button type="button" class="nm" tabindex="-1" onclick={(e) => onopen(row, e.currentTarget)}>{row.name ?? row.symbol ?? '이름 없음'}</button>
              <span class="sub">
                <span class="mono">{row.symbol ?? '—'}</span>
                {#if row.sector}· {row.sector}{/if}
                {#if row.sector_rs_flag}· 섹터 <Term domain="sectorFlag" code={row.sector_rs_flag} />{/if}
              </span>
            </span>
            <span role="gridcell" use:tip={row.grade ? `근거 축 ${row.grade.axes_hit.join(', ') || '없음'} · 빠진 축 ${row.grade.axes_missing.join(', ') || '없음'} · ${row.grade.basis ?? ''}` : null}>
              <span class="grade">{row.grade?.grade ?? '—'}</span>
              {#if row.grade && row.grade.axes_hit.length}<span class="sub"><Term domain="axis" code={row.grade.axes_hit[0]} />{row.grade.axes_hit.length > 1 ? ` 외 ${row.grade.axes_hit.length - 1}` : ''}</span>{/if}
            </span>
            <span role="gridcell" class="tnum scores">
              <span>{scoreText(row.scores.context)}</span>
              <span class="sub">{scoreText(row.scores.swing)} · {scoreText(row.scores.intraday)}</span>
            </span>
            <span role="gridcell" class="c-strat">
              <span><Term domain="strategy" code={row.scan_strategy ?? row.scan_strategies[0] ?? null} empty="스캔 전략 없음" /> →</span>
              <span class="sub">
                {#if supported(row).length}
                  {#each supported(row) as p, j (p)}{j > 0 ? ' · ' : ''}<Term domain="strategy" code={p} />{/each}
                {:else if market === 'KR'}
                  <Term domain="strategy" code={row.entry_strategy} empty="정합 결과 없음" />
                {:else}
                  <Term domain="strategy" code={row.playbook} empty="플레이북 없음" />
                {/if}
              </span>
            </span>
            <span role="gridcell" class="tnum" use:tip={levelTip(row)}>
              <span>지지 {priceText(row.key_levels?.support ?? null, market)}</span>
              <span class="sub">저항 {priceText(row.key_levels?.resistance ?? null, market)}</span>
            </span>
            <span role="gridcell" class="num tnum" use:tip={priceTip(row)}>
              <span>{priceText(row.current_price, market)}</span>
              <span class="sub">{row.current_price === null ? '현재가 없음' : row.current_price_stale ? 'STALE' : row.current_price_asof ? kstStamp(row.current_price_asof, now.minute) : ''}</span>
            </span>
            <span role="gridcell" class="c-bot" use:tip={runnerTip(row)}>
              {#if !runnerKnown || row.runner === null}
                <span class="muted">모름</span>
              {:else if r === null}
                <span class="muted">러너 후보 아님</span>
              {:else}
                <span><Term domain="candidateState" code={r.state} />{row.runner && row.runner.length > 1 ? ` 외 ${row.runner.length - 1}` : ''}</span>
                <span class="sub">
                  {#if r.entry_state}<Term domain="entryState" code={r.entry_state} />{/if}{#if r.wait_label}{r.entry_state ? ' · ' : ''}{r.wait_label}{/if}{#if r.last_why_not}{r.entry_state || r.wait_label ? ' · ' : ''}<Term domain="noTrade" code={r.last_why_not} />{/if}{#if !r.entry_state && !r.wait_label && !r.last_why_not}시나리오 전{/if}
                </span>
              {/if}
            </span>
            <span role="gridcell" class="c-heart" aria-label={row.watchlisted === true ? '관심종목' : row.watchlisted === false ? '관심종목 아님' : '관심 여부 모름'}>{row.watchlisted === true ? '♥' : row.watchlisted === false ? '♡' : '·'}</span>
            <span role="gridcell" class="c-cmp">
              <input
                type="checkbox"
                tabindex="-1"
                checked={picked}
                disabled={!picked && compare.length >= COMPARE_MAX}
                aria-label="{row.name ?? row.symbol} 비교에 담기"
                onchange={() => oncompare(row)}
              />
            </span>
          </div>
        {/each}
      </div>
    </div>
  </div>
</div>

<style>
  .wrap {
    min-width: 0;
    overflow-x: auto;
  }

  .viewport {
    /* D2 는 9/12 칸(1440 폭에서 ≈ 860px) — 열 최소 폭 합이 그 안에 들게. 좁으면 표 안에서만 가로로 밀린다. */
    --cols: 2.6em minmax(8.5em, 1.4fr) 4.4em 5.8em minmax(8.5em, 1.3fr) 7em 6.6em minmax(8.5em, 1.4fr) 1.6em 2.2em;
    position: relative;
    min-width: 820px;
    height: min(66vh, 720px);
    overflow-y: auto;
    overscroll-behavior: contain;
    contain: strict;
    outline: none;
    border-top: 1px solid var(--line);
  }

  .viewport:focus-visible {
    box-shadow: inset 0 0 0 2px var(--accent);
  }

  .head,
  .row {
    display: grid;
    grid-template-columns: var(--cols);
    column-gap: 8px;
    align-items: center;
  }

  .head {
    position: sticky;
    top: 0;
    z-index: 1;
    height: 36px;
    padding: 0 8px;
    background: var(--bg);
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-12);
    color: var(--ink3);
    white-space: nowrap;
  }

  .body {
    position: relative;
  }

  .slice {
    position: absolute;
    inset: 0 0 auto 0;
    will-change: transform;
  }

  .row {
    height: 60px;
    padding: 0 8px;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-14);
    contain: layout;
  }

  .row > span {
    display: grid;
    gap: 2px;
    min-width: 0;
    overflow-wrap: anywhere;
    line-height: 1.3;
  }

  .row:hover,
  .row.active {
    background: var(--s1);
  }

  .row.active {
    box-shadow: inset 2px 0 0 var(--accent);
  }

  .row.stale .num > span:first-child {
    color: var(--ink3);
  }

  .num {
    text-align: right;
  }

  .sub {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .nm {
    padding: 0;
    background: none;
    border: 0;
    color: var(--ink);
    font: inherit;
    font-weight: 500;
    text-align: left;
    cursor: pointer;
    overflow-wrap: anywhere;
  }

  .nm:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .grade {
    font: 600 var(--fs-15) / 1 var(--f-mono);
  }

  .muted {
    color: var(--ink3);
  }

  .c-heart {
    text-align: center;
    color: var(--ink2);
  }

  .c-cmp {
    justify-items: center;
  }

  .c-cmp input {
    width: 16px;
    height: 16px;
    accent-color: var(--accent);
  }
</style>
