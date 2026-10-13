<script lang="ts">
  /**
   * 후보 목록(§17.1, 2026-09-27 대표님 "리스트에는 기준가·현재가·변화율 정도만") — 순위 · 종목(이름+코드, 아래 작은 한 줄 = 스캔 전략
   * → 진입 대기) · 등급+점수 한 칸 · 기준가 · 현재가 · 변화율. 그 밖의 근거는 고른 종목의 정보 카드가 싣는다.
   * 가상 스크롤(§13 단계 4): 행 높이 고정, 보이는 행 + 위아래 8행만 그린다. 폰(≤640px)은 같은 행을 두 줄 카드로 — 가로 스크롤 없음.
   * 값은 서버 행 그대로(변화율도 서버 %). 키보드: 목록에 포커스 → ↑↓·J·K 로 고르기, Home·End.
   */
  import { exposeLive } from '../../data/client.svelte';
  import type { DiscoverMarket, ScanRow } from '../../data/discover';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Mark from '../../widgets/state/Mark.svelte';
  import Term from '../../widgets/Term.svelte';
  import { gradeScoreText, pctText, priceText, scrollToRow, signTone, virtualWindow } from './view';

  let {
    rows,
    market,
    selected,
    onselect,
  }: {
    rows: readonly ScanRow[];
    market: DiscoverMarket;
    /** 고른 종목 코드(없으면 null). */
    selected: string | null;
    onselect: (row: ScanRow) => void;
  } = $props();

  // ⑩ 보이는 종목을 수집기가 오늘 1분봉으로 받게 알린다(정민님 결정 2026-10-13 — 수요 알림만, 판정·주문과 무관). 스캔 후보 목록.
  $effect(() => exposeLive('LIST', rows.flatMap((r) => (r.symbol ? [{ market: r.market, symbol: r.symbol }] : []))));

  const OVERSCAN = 8;
  let narrow = $state(typeof matchMedia !== 'undefined' && matchMedia('(max-width: 640px)').matches);
  $effect(() => {
    if (typeof matchMedia === 'undefined') return;
    const mq = matchMedia('(max-width: 640px)');
    const on = () => (narrow = mq.matches);
    mq.addEventListener('change', on);
    return () => mq.removeEventListener('change', on);
  });
  const ROW = $derived(narrow ? 76 : 60);

  let viewport = $state<HTMLDivElement | null>(null);
  let scrollTop = $state(0);
  let height = $state(600);
  let frame = 0;

  const win = $derived(virtualWindow(scrollTop, height, ROW, rows.length, OVERSCAN));
  const slice = $derived(rows.slice(win.start, win.end));
  const activeIndex = $derived(rows.findIndex((r) => r.symbol === selected));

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

  function move(to: number) {
    if (rows.length === 0 || !viewport) return;
    const index = Math.min(rows.length - 1, Math.max(0, to));
    viewport.scrollTop = scrollToRow(viewport.scrollTop, height - (narrow ? 0 : 32), ROW, index);
    onselect(rows[index]);
  }

  function onKey(event: KeyboardEvent) {
    if (event.target !== viewport) return;
    const k = event.key;
    const at = activeIndex < 0 ? -1 : activeIndex;
    if (k === 'ArrowDown' || k === 'j' || k === 'J') {
      event.preventDefault();
      move(at + 1);
    } else if (k === 'ArrowUp' || k === 'k' || k === 'K') {
      event.preventDefault();
      move(Math.max(0, at - 1));
    } else if (k === 'Home') {
      event.preventDefault();
      move(0);
    } else if (k === 'End') {
      event.preventDefault();
      move(rows.length - 1);
    } else if (k === 'Enter' && at >= 0) {
      event.preventDefault();
      onselect(rows[at]);
    }
  }

  function refTip(row: ScanRow): string {
    const ref = row.reference_price;
    const what = ref.basis === 'SCAN_PRICE' ? '스캔 때 가격' : '스캔 포착 가격';
    return `기준가 = ${what}${ref.as_of ? ` · ${kstStamp(ref.as_of, now.minute)}` : ''}`;
  }

  const BASIS_WORD: Record<string, string> = { EXPORT_MARK: '스캔 내보내기 시세', RUNNER_MARK: '러너 기준가', LAST_DAILY_CLOSE: '직전 완료 일봉 종가' };

  function curTip(row: ScanRow): string | null {
    if (row.current_price === null) return row.blank_reason ?? '현재가 없음';
    const basis = row.current_price_basis ? BASIS_WORD[row.current_price_basis] : null;
    const when = row.current_price_asof ? kstStamp(row.current_price_asof, now.minute) : row.current_price_date;
    return [basis, when].filter(Boolean).join(' · ') || null;
  }
</script>

<div
  class="viewport"
  class:narrow
  bind:this={viewport}
  bind:clientHeight={height}
  onscroll={onScroll}
  onkeydown={onKey}
  tabindex="0"
  role="listbox"
  aria-label="후보 목록 — 화살표·J·K 로 고르기"
  aria-activedescendant={activeIndex >= 0 ? `cand-${market}-${activeIndex}` : undefined}
>
  {#if !narrow}
    <div class="head" aria-hidden="true">
      <span class="c-rank">순위</span>
      <span>종목</span>
      <span use:tip={'등급(5축 적중 수) · 종합 점수(0–100) — 생산자 값'}>등급·점수</span>
      <span class="num">기준가</span>
      <span class="num">현재가</span>
      <span class="num">변화율</span>
    </div>
  {/if}
  <div class="body" style:height="{win.total}px">
    <div class="slice" style:transform="translateY({win.offset}px)">
      {#each slice as row, i (`${row.symbol}-${row.display_rank ?? row.rank}-${i + win.start}`)}
        {@const index = win.start + i}
        {@const pct = row.change?.pct ?? null}
        {@const tone = signTone(pct)}
        <button
          type="button"
          class="row"
          class:on={row.symbol !== null && row.symbol === selected}
          style:height="{ROW}px"
          role="option"
          aria-selected={row.symbol !== null && row.symbol === selected}
          id="cand-{market}-{index}"
          tabindex="-1"
          onclick={() => onselect(row)}
        >
          <span class="c-rank tnum">{row.display_rank ?? row.rank ?? '—'}</span>
          <span class="c-name">
            <span class="nm">{row.name ?? row.symbol ?? '이름 없음'} <span class="code mono">{row.symbol ?? ''}</span></span>
            <span class="sub">
              <Term domain="strategy" code={row.scan_strategy ?? row.playbook ?? row.candidate_types[0] ?? null} empty="스캔 전략 없음" />{#if row.entry_strategy}{' → '}<Term domain="strategy" code={row.entry_strategy} />{/if}
            </span>
          </span>
          <span class="c-grade tnum" use:tip={row.grade ? `등급 근거 축 ${row.grade.axes_hit.length}개 적중` : '등급 없음'}>
            <b>{row.grade?.grade ?? '—'}</b>
            {gradeScoreText(row).split(' ')[1]}
          </span>
          <span class="px">
            <span class="c-ref num tnum" use:tip={refTip(row)}><span class="lbl">{'기준 '}</span>{priceText(row.reference_price.value, market)}</span>
            <span class="c-cur num tnum" class:stale={row.current_price_stale === true} use:tip={curTip(row)}>
              <span class="lbl">{'현재 '}</span>{priceText(row.current_price, market)}{#if row.current_price_stale === true}<Mark reason="현재가 낡음 — 마지막 시세 시각 이후 갱신 없음" passive />{/if}
            </span>
            <span class="c-chg num tnum tone-{tone}" use:tip={row.change?.blank_reason ?? '(현재가 − 기준가) ÷ 기준가'}>{pctText(pct)}</span>
          </span>
        </button>
      {/each}
    </div>
  </div>
</div>

<style>
  .viewport {
    --cols: 2.2em minmax(0, 1fr) 4.6em 6.2em 6.2em 5.2em;
    position: relative;
    height: min(72vh, 780px);
    overflow-y: auto;
    overflow-x: hidden;
    overscroll-behavior: contain;
    outline: none;
    border-top: 1px solid var(--line);
  }

  .viewport:focus-visible {
    box-shadow: inset 0 0 0 1px var(--pt);
  }

  .head,
  .row {
    display: grid;
    grid-template-columns: var(--cols);
    column-gap: 10px;
    align-items: center;
    width: 100%;
  }

  .head {
    position: sticky;
    top: 0;
    z-index: 1;
    height: 32px;
    padding: 0 10px;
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
    padding: 0 10px;
    border: 0;
    border-bottom: 1px solid var(--line);
    background: none;
    color: var(--ink);
    font: inherit;
    font-size: var(--fs-14);
    text-align: left;
    cursor: pointer;
  }

  .row:hover {
    background: var(--s1);
  }

  .row.on {
    background: var(--s1);
    background: var(--s3);
  }

  .row > span {
    min-width: 0;
    line-height: 1.3;
  }

  .c-name {
    display: grid;
    gap: 2px;
  }

  .nm {
    font-weight: 500;
    overflow-wrap: anywhere;
  }

  .code {
    font-size: var(--fs-12);
    color: var(--ink3);
    font-weight: 400;
  }

  .sub {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .c-rank {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .c-grade b {
    font: 600 var(--fs-15) / 1 var(--f-mono);
    margin-right: 4px;
  }

  .num {
    text-align: right;
  }

  .c-cur {
    display: inline-flex;
    justify-content: flex-end;
    align-items: center;
    gap: 4px;
  }

  .c-cur.stale {
    color: var(--ink2);
  }

  .tone-up {
    color: var(--up);
  }

  .tone-down {
    color: var(--down);
  }

  .tone-flat {
    color: var(--ink2);
  }

  .px {
    display: contents;
  }

  .lbl {
    display: none;
  }

  /* 폰: 표 → 두 줄 카드 행(가로 스크롤 없음). 1줄 = 순위·종목(+스캔 전략)·등급점수, 2줄 = 기준가 · 현재가 · 변화율. */
  .narrow {
    height: min(70vh, 640px);
  }

  .narrow .row {
    grid-template-columns: 2em minmax(0, 1fr) auto;
    grid-template-rows: auto auto;
    row-gap: 4px;
    align-content: center;
    padding: 0 8px;
  }

  .narrow .c-rank {
    grid-row: 1 / 3;
    align-self: start;
    padding-top: 2px;
  }

  .narrow .c-grade {
    align-self: start;
  }

  .narrow .px {
    grid-column: 2 / 4;
    grid-row: 2;
    display: flex;
    flex-wrap: wrap;
    gap: 2px 14px;
    align-items: baseline;
    font-size: var(--fs-13);
  }

  .narrow .c-chg {
    margin-left: auto;
  }

  .narrow .lbl {
    display: inline;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .narrow .c-name .sub {
    display: none;
  }
</style>
