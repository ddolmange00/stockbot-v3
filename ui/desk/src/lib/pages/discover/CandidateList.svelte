<script lang="ts">
  /**
   * 러너 후보 목록(§17 `ui.discover.v1` runner — 러너의 그 시장 열린 후보, 서버 순서 = 최근 발굴 먼저, 순위 아님).
   * 칸 = 종목(이름·코드, 아래 작은 한 줄 = 패키지 · 발견 축 · 기다리는 것) · 상태(후보 상태 · 진입 단계) · 등급(러너가 다시 적은
   * §3-3 등급, 등급 규칙 없는 패키지는 "규칙 없음", 문서가 없으면 빈 원 + 레지스트리 원인) · 진입가 · 현재가(러너 기준가) · 진입까지.
   * 행 = 러너 후보 서랍(P-02 — 등급·화면·검색식·태그·자본 순위·수급). 국장·미장 같은 깊이.
   * 가상 스크롤(§13 단계 4): 행 높이 고정, 보이는 행 + 위아래 8행만 그린다. 폰(≤640px)은 같은 행을 두 줄 카드로 — 가로 스크롤 없음.
   * 키보드: 목록에 포커스 → ↑↓·J·K 로 옮기기, Home·End, Enter 로 서랍.
   */
  import { exposeLive } from '../../data/client.svelte';
  import type { DiscoverMarket } from '../../data/discover';
  import type { RunnerCandidateRow } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Mark from '../../widgets/state/Mark.svelte';
  import Term from '../../widgets/Term.svelte';
  import { decimalText, distanceCell, markCell } from '../auto/view';
  import { gradeCell, scrollToRow, virtualWindow } from './view';

  let { rows, market }: { rows: readonly RunnerCandidateRow[]; market: DiscoverMarket } = $props();

  // ⑩ 보이는 종목을 수집기가 오늘 1분봉으로 받게 알린다(정민님 결정 2026-10-13 — 수요 알림만, 판정·주문과 무관). 러너 후보 목록.
  $effect(() => exposeLive('LIST', rows.flatMap((r) => (r.symbol ? [{ market, symbol: r.symbol }] : []))));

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
  /** 키보드로 옮긴 행(서랍은 Enter·누름으로만 연다). */
  let active = $state(-1);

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

  function open(row: RunnerCandidateRow, from: HTMLElement | null) {
    overlays.open('drawer', { type: 'runtimeCandidate', id: row.candidate_id }, { returnFocus: from ?? viewport });
  }

  function move(to: number) {
    if (rows.length === 0 || !viewport) return;
    const index = Math.min(rows.length - 1, Math.max(0, to));
    viewport.scrollTop = scrollToRow(viewport.scrollTop, height - (narrow ? 0 : 32), ROW, index);
    active = index;
  }

  function onKey(event: KeyboardEvent) {
    if (event.target !== viewport) return;
    const k = event.key;
    if (k === 'ArrowDown' || k === 'j' || k === 'J') {
      event.preventDefault();
      move(active + 1);
    } else if (k === 'ArrowUp' || k === 'k' || k === 'K') {
      event.preventDefault();
      move(Math.max(0, active - 1));
    } else if (k === 'Home') {
      event.preventDefault();
      move(0);
    } else if (k === 'End') {
      event.preventDefault();
      move(rows.length - 1);
    } else if (k === 'Enter' && active >= 0 && active < rows.length) {
      event.preventDefault();
      open(rows[active], viewport);
    }
  }

  function entryTip(row: RunnerCandidateRow): string | null {
    if (row.scenario) return `시나리오 ${row.scenario.scenario_id} · 개정 ${row.scenario.revision}`;
    return `시나리오 없음 — 아직 ${say('candidateState', row.state, row.state)} 단계`;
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
  aria-label="러너 후보 목록 — 화살표·J·K 로 옮기고 Enter 로 서랍"
  aria-activedescendant={active >= 0 ? `cand-${market}-${active}` : undefined}
>
  {#if !narrow}
    <div class="head" aria-hidden="true">
      <span>종목</span>
      <span>상태</span>
      <span use:tip={'러너가 시나리오 평가 문서에 다시 적은 등급 — 등급 규칙이 없는 패키지는 화면·검색식 기록만'}>등급</span>
      <span class="num">진입가</span>
      <span class="num">현재가</span>
      <span class="num" use:tip={'러너 기준가에서 시나리오 진입가까지(러너 표시 평가 값)'}>진입까지</span>
    </div>
  {/if}
  <div class="body" style:height="{win.total}px">
    <div class="slice" style:transform="translateY({win.offset}px)">
      {#each slice as row, i (row.candidate_id)}
        {@const index = win.start + i}
        {@const g = gradeCell(row.candidate_grade)}
        {@const cur = markCell(row.current, now.ms)}
        {@const dist = row.distance ? distanceCell(row.distance.entry, row.distance) : null}
        <button
          type="button"
          class="row"
          class:on={index === active}
          style:height="{ROW}px"
          role="option"
          aria-selected={index === active}
          id="cand-{market}-{index}"
          tabindex="-1"
          onclick={(e) => {
            active = index;
            open(row, e.currentTarget);
          }}
        >
          <span class="c-name">
            <span class="nm">{row.name ?? row.symbol ?? row.instrument_id} <span class="code mono">{row.symbol ?? ''}</span></span>
            <span class="sub">
              <span use:tip={`판 ${row.strategy_version} · 발견 ${row.created_at ? kstStamp(row.created_at, now.minute) : '—'}`}><Term domain="strategy" code={row.strategy_id} /></span>
              · <Term domain="discoveryAxis" code={row.discovery_axis} />{#if row.scenario} · {row.scenario.wait_label}{/if}
            </span>
          </span>
          <span class="c-state">
            <Term domain="candidateState" code={row.state} />{#if row.entry_state}<span class="dim"> · <Term domain="entryState" code={row.entry_state} /></span>{/if}
          </span>
          <span class="c-grade" use:tip={g.tip}>
            {#if g.mark}<Mark reason={g.tip} tone="muted" label="등급" passive />{:else}<b class:word={g.text.length > 1}>{g.text}</b>{/if}
          </span>
          <span class="px">
            <span class="c-entry num tnum" use:tip={entryTip(row)}><span class="lbl">{'진입 '}</span>{row.scenario ? decimalText(row.scenario.entry) : '—'}</span>
            <span class="c-cur num tnum" class:stale={cur.stale} use:tip={cur.tip}><span class="lbl">{'현재 '}</span>{cur.text}{#if cur.stale}<Mark reason="러너 기준가 낡음 — 마지막 시세 시각 이후 갱신 없음" passive />{/if}</span>
            <span class="c-dist num tnum" use:tip={dist?.tip ?? (row.scenario ? (row.distance === null ? '이 조회 모델에는 러너 거리가 없음(세대 10 이전 러너)' : null) : '시나리오가 없어 진입가 없음')}><span class="lbl">{'진입까지 '}</span>{dist?.text ?? '—'}</span>
          </span>
        </button>
      {/each}
    </div>
  </div>
</div>

<style>
  .viewport {
    --cols: minmax(0, 1fr) 8.5em 4.4em 6.6em 6.6em 5.6em;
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

  .row:hover,
  .row.on {
    background: var(--s1);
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

  .c-state {
    font-size: var(--fs-13);
    overflow-wrap: anywhere;
  }

  .dim {
    color: var(--ink3);
  }

  .c-grade b {
    font: 600 var(--fs-15) / 1 var(--f-mono);
  }

  .c-grade b.word {
    font-family: inherit;
    font-size: var(--fs-12);
    font-weight: 500;
    line-height: 1.2;
    color: var(--ink2);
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

  .px {
    display: contents;
  }

  .lbl {
    display: none;
  }

  /* 폰: 표 → 두 줄 카드 행(가로 스크롤 없음). 1줄 = 종목(+패키지)·상태·등급, 2줄 = 진입가 · 현재가 · 진입까지. */
  .narrow {
    height: min(70vh, 640px);
  }

  .narrow .row {
    grid-template-columns: minmax(0, 1fr) auto auto;
    grid-template-rows: auto auto;
    row-gap: 4px;
    align-content: center;
    padding: 0 8px;
  }

  .narrow .c-grade,
  .narrow .c-state {
    align-self: start;
  }

  .narrow .px {
    grid-column: 1 / 4;
    grid-row: 2;
    display: flex;
    flex-wrap: wrap;
    gap: 2px 14px;
    align-items: baseline;
    font-size: var(--fs-13);
  }

  .narrow .c-dist {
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
