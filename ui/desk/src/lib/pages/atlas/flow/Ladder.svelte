<script lang="ts">
  /**
   * 흐름 지도 순위 — 지금 단계 항목을 서버 값으로 정렬(값의 순서일 뿐 점수 아님). 옛 시장 지도의 "업종 범례"를 대신한다.
   * 한 번 누름 = 선택(그래프와 같은 선택) · → = 안으로(종목이면 그 종목 관계망 — 2026-11-03). 종목 단계는 전부 싣는다(그래프는 시총 큰 일부만).
   * 종목 단계의 '걸친 섹터' 열 = 서버 `spans`(섹터 ETF 편입으로 걸친 다른 선언 섹터) + 거르개 [걸친 종목만] — 2026-10-21 옛 '여러 섹터에
   * 걸친 종목' 보기를 이 열로 옮겼다(걸친 종목이 없는 단계면 열도 거르개도 없다).
   */
  import { mcapText } from '../view';
  import { bpPct, type DayChanges } from '../dayChange';
  import { kstStamp } from '../../../format';
  import { now } from '../../../now.svelte';
  import Sheet from '../../../shell/Sheet.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
  import { axisWords, coordBlank, coords, coordText, quadrantAt, quadrantWords, shareText, streakAt, type Axes, type FlowItem, type LevelView, type SortKey } from './model';

  let {
    view,
    items,
    axes,
    window,
    sel,
    sort,
    mcapUnit,
    botCodes,
    changes,
    sectorName,
    spansOnly,
    onsort,
    onselect,
    ondive,
    onspans,
  }: {
    view: LevelView;
    items: FlowItem[];
    axes: Axes;
    window: number;
    sel: string | null;
    sort: SortKey;
    mcapUnit: string;
    botCodes: ReadonlySet<string>;
    /** 종목 등락(서버 값, 한 갈래 — dayChange.ts) — 없으면 null(지도 응답 전). */
    changes: DayChanges | null;
    /** 섹터 id → 이름(서버 `sectors`). */
    sectorName: (id: string) => string;
    spansOnly: boolean;
    onsort: (s: SortKey) => void;
    onselect: (key: string) => void;
    ondive: (key: string) => void;
    onspans: (on: boolean) => void;
  } = $props();

  /** 걸친 종목이 있는 단계인가(종목 단계만 `spans` 가 찬다). */
  const spanCount = $derived(view.level === 'FIELD' ? items.filter((it) => it.spans.length > 0).length : 0);
  const withSpans = $derived(spanCount > 0);
  const shown = $derived(withSpans && spansOnly ? items.filter((it) => it.spans.length > 0) : items);

  const KIND = { MARKET: '섹터', SECTOR: '분야', FIELD: '종목' } as const;

  /** 종목 행의 등락 한 토막 — 오늘(장중 스윕) 또는 지난 세션 종가(날짜), 값 없으면 없음. 기준·규칙은 툴팁. */
  function move(code: string | null): { text: string; tone: string; tip: string } | null {
    if (code === null || changes === null) return null;
    const bp = changes.bp.get(code);
    if (bp === undefined) return null;
    const date = changes.date.get(code);
    const when = changes.basis === 'LIVE' ? `오늘${changes.asOf ? ` · 스윕 ${kstStamp(changes.asOf, now.ms)}` : ''}` : `종가${date ? ` ${date}` : ''}`;
    return { text: `${changes.basis === 'LIVE' ? '오늘' : '지난 세션'} ${bpPct(bp)}`, tone: bp > 0 ? 'up' : bp < 0 ? 'down' : 'flat', tip: `${when} — ${changes.rule}` };
  }
  const words = $derived(axisWords(axes));
  const tone = (v: number | null) => (v === null ? 'none' : v > 0.0049 ? 'up' : v < -0.0049 ? 'down' : 'flat');

  // ─── 폰(2026-10-26 폰 문법 — 50–60px 이름 칸 · 10.5px 글자 표 대신): 한 항목 = 이름 | 가로축 값, 회색 줄 = 사분면 · 보조 값 ───
  /** 폰 본문에 그리는 행 수 — 나머지는 [전체 보기] 시트(같은 행). */
  const PHONE_ROWS = 8;
  let all = $state(false);
  /** 폰 행 회색 한 줄 — 사분면(머문 거래일) · 세로축 값 · 비중 또는 시총 · 종목 수 · 후보·보유 · 오늘 등락(종목). 값은 서버 그대로. */
  function phoneLine(it: FlowItem): string {
    const c = coords(it, axes);
    const q = quadrantAt(it, axes);
    const n = streakAt(it, axes);
    const mv = it.kind === 'INSTRUMENT' ? move(it.code) : null;
    return [
      q ? `${quadrantWords(q, axes).name}${n !== null ? ` ${n}일` : ''}` : null,
      `${words.y} ${coordText(c.y, axes, 'y') ?? '값 없음'}`,
      mv ? mv.text : null,
      it.shareBp !== null ? `비중 ${shareText(it.shareBp)}` : (mcapText(it.mcap, mcapUnit) ?? null),
      it.count !== null ? `${it.count.toLocaleString('ko-KR')}종목` : null,
      it.code && botCodes.has(it.code) ? '후보·보유' : null,
      withSpans && it.spans.length ? `걸친 섹터 ${it.spans.map(sectorName).join(' · ')}` : null,
    ]
      .filter(Boolean)
      .join(' · ');
  }
  const phoneTone = (v: number | null): 'up' | 'down' | null => (tone(v) === 'up' ? 'up' : tone(v) === 'down' ? 'down' : null);
  /** 폰 목록 머리 아래 한 줄 — 큰 숫자가 무엇인지(시점). */
  const phoneCap = $derived(
    `큰 숫자 = ${words.x}${axes.rot ? '(100 기준)' : axes.fund ? '' : ' 부모 대비'}${axes.rot ? ` · ${axes.rot.dates[Math.round(axes.rot.t)] ?? ''}` : axes.fund ? ` · ${axes.fund.quarters[Math.round(axes.fund.t)] ?? ''}` : ''}`,
  );
  const foot = $derived(`${axes.fund ? '비중 변화 부호' : `${window}세션`} 색 기준 · 값은 서버 계산(${axes.fund ? `비중 변화 %p · 가격 뺀 순매수 % · ${axes.fund.quarters[Math.round(axes.fund.t)] ?? ''}` : axes.rot ? `상대 추세·추세 변화 100 기준 · ${axes.rot.dates[Math.round(axes.rot.t)] ?? ''}` : '부모 대비 %p'})${axes.rot ? ' · 사분면 옆 = 머문 거래일' : ''}`);

  let list = $state<HTMLOListElement | undefined>(undefined);
  // 고른 행이 보이게 — 목록 안에서만 굴린다(페이지는 움직이지 않는다).
  $effect(() => {
    if (!sel || !list) return;
    const el = list.querySelector<HTMLElement>(`[data-key="${CSS.escape(sel)}"]`);
    if (!el) return;
    const top = el.offsetTop;
    if (top < list.scrollTop) list.scrollTop = top;
    else if (top + el.offsetHeight > list.scrollTop + list.clientHeight) list.scrollTop = top + el.offsetHeight - list.clientHeight;
  });
</script>

<div class="ladder">
  <div class="head">
    <h3>{KIND[view.level]} 순위 <span>{view.parent.name} 기준</span></h3>
    <label>
      <span class="sr">정렬</span>
      <select value={sort} onchange={(e) => onsort((e.currentTarget as HTMLSelectElement).value as SortKey)}>
        <option value="long">{words.x}{axes.rot || axes.fund ? '' : ' 부모 대비'} 순</option>
        <option value="short">{words.y}{axes.rot || axes.fund ? '' : ' 부모 대비'} 순</option>
        <option value="mcap">시총 순</option>
      </select>
    </label>
  </div>
  {#if withSpans}
    <label class="only">
      <input type="checkbox" checked={spansOnly} onchange={(e) => onspans((e.currentTarget as HTMLInputElement).checked)} />
      여러 섹터에 걸친 종목만 <span class="tnum">{spanCount}</span>
    </label>
  {/if}
  {#if viewport.narrow}
    <!-- 폰: 위 8행 + [전체 보기] 시트(같은 행 전부 · 계산 기준 줄). 행을 누르면 고르고(그림과 같은 선택) 그 값 시트가 뜬다 — 안으로 · 종목분석은 그 시트에서. -->
    <p class="cap" use:tip={foot}>{phoneCap}</p>
    <div class="prows">
      {#each shown.slice(0, PHONE_ROWS) as it (it.key)}{@render prow(it, false)}{/each}
    </div>
    {#if shown.length > PHONE_ROWS}
      <button type="button" class="pall press" aria-haspopup="dialog" onclick={() => (all = true)}>{KIND[view.level]} 순위 전체 보기 · {shown.length.toLocaleString('ko-KR')}</button>
    {/if}
    <Sheet open={all} onclose={() => (all = false)} label="{KIND[view.level]} 순위">
      {#snippet head()}<h2 class="psh">{KIND[view.level]} 순위 <span>{view.parent.name} 기준</span></h2>{/snippet}
      <div class="psb">
        <p class="cap">{phoneCap}</p>
        {#each shown as it (it.key)}{@render prow(it, true)}{/each}
        <p class="foot">{foot}</p>
      </div>
    </Sheet>
  {:else}
  <div class="cols" class:spans={withSpans} aria-hidden="true"><span></span><span>이름</span><span>{words.x}</span><span>{words.y}</span><span>사분면</span>{#if withSpans}<span>걸친 섹터</span>{/if}<span></span></div>
  <ol bind:this={list}>
    {#each shown as it, i (it.key)}
      {@const c = coords(it, axes)}
      {@const q = quadrantAt(it, axes)}
      {@const n = streakAt(it, axes)}
      {@const mv = it.kind === 'INSTRUMENT' ? move(it.code) : null}
      <li data-key={it.key} aria-current={it.key === sel}>
        <button type="button" class="row" class:spans={withSpans} onclick={() => onselect(it.key)}>
          <span class="rk tnum">{i + 1}</span>
          <span class="nm">
            <b>{it.name}</b>
            <small>
              {#if it.code}<span class="mono">{it.code}</span> · {/if}{it.shareBp !== null ? `비중 ${shareText(it.shareBp)}` : (mcapText(it.mcap, mcapUnit) ?? '시총 없음')}{it.count !== null ? ` · ${it.count.toLocaleString('ko-KR')}종목` : ''}{it.code && botCodes.has(it.code) ? ' · 후보·보유' : ''}{#if mv} · <span class="mv tone-{mv.tone}" title={mv.tip}>{mv.text}</span>{/if}
            </small>
          </span>
          <span class="v tnum tone-{tone(c.x)}" title={coordBlank(it, axes, 'x') ?? undefined}>{coordText(c.x, axes) ?? '—'}</span>
          <span class="v tnum tone-{tone(c.y)}" title={coordBlank(it, axes, 'y') ?? undefined}>{coordText(c.y, axes, 'y') ?? '—'}</span>
          <span class="q q-{q ?? 'none'}" title={n !== null ? `${n}거래일째` : undefined}>{q ? quadrantWords(q, axes).name : '—'}{#if n !== null}<small class="tnum">{n}일</small>{/if}</span>
          {#if withSpans}<span class="sp">{it.spans.map(sectorName).join(' · ')}</span>{/if}
        </button>
        <button type="button" class="go" aria-label="{it.name} {it.kind === 'INSTRUMENT' ? '관계망' : '안으로'}" onclick={() => ondive(it.key)}>→</button>
      </li>
    {/each}
  </ol>
  <p class="foot">{foot}</p>
  {/if}
</div>

{#snippet prow(it: FlowItem, inSheet: boolean)}
  {@const c = coords(it, axes)}
  {@const x = coordText(c.x, axes)}
  <PhoneRow
    title={it.name}
    aside={it.code}
    line={phoneLine(it)}
    value={x}
    valueTone={phoneTone(c.x)}
    note={x === null ? '값 없음' : null}
    label="{it.name} — 누르면 값 전부"
    onopen={() => {
      if (inSheet) all = false;
      onselect(it.key);
    }}
  />
{/snippet}

<style>
  .ladder {
    display: grid;
    gap: 6px;
    min-width: 0;
  }

  .head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
  }

  h3 {
    font-size: var(--fs-15);
    font-weight: 650;
    color: var(--ink);
  }

  h3 span {
    margin-left: 6px;
    font-size: var(--fs-12);
    font-weight: 400;
    color: var(--ink3);
  }

  select {
    height: 30px;
    padding: 0 6px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    background: var(--bg);
    color: var(--ink2);
    font-size: var(--fs-13);
  }

  .cols,
  .row {
    display: grid;
    grid-template-columns: 18px minmax(0, 1fr) 58px 58px 38px;
    gap: 8px;
    align-items: center;
  }

  .cols {
    padding: 0 30px 4px 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .cols.spans,
  .row.spans {
    grid-template-columns: 18px minmax(0, 1fr) 58px 58px 38px minmax(64px, 0.7fr);
  }

  .cols span:nth-child(n + 3) {
    text-align: right;
  }

  .cols.spans span:nth-child(6) {
    text-align: left;
  }

  .only {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .sp {
    font-size: var(--fs-12);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  ol {
    position: relative;
    max-height: clamp(380px, calc(100vh - 380px), 620px);
    overflow-y: auto;
    margin: 0;
    padding: 0;
    list-style: none;
    border-top: 1px solid var(--line);
  }

  li {
    display: flex;
    align-items: center;
    border-bottom: 1px solid var(--line);
  }

  li[aria-current='true'] {
    background: var(--s3);
  }

  .row {
    flex: 1;
    min-width: 0;
    padding: 7px 6px;
    text-align: left;
    color: var(--ink);
  }

  .row:hover {
    background: var(--s1);
  }

  .rk {
    font-size: var(--fs-12);
    color: var(--ink3);
    text-align: right;
  }

  .nm {
    min-width: 0;
  }

  .nm b {
    display: block;
    font-weight: 600;
    font-size: var(--fs-14);
    line-height: 1.3;
    overflow-wrap: anywhere;
  }

  .nm small {
    display: block;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .v {
    text-align: right;
    font-family: var(--f-mono);
    font-size: var(--fs-13);
  }

  .q {
    text-align: right;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .q small {
    display: block;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .q-LEAD {
    color: var(--up);
  }

  .q-LAG {
    color: var(--down);
  }

  .go {
    flex: none;
    width: 26px;
    height: 26px;
    margin-right: 4px;
    border-radius: 50%;
    color: var(--ink3);
  }

  .go:hover {
    background: var(--ink);
    color: var(--bg);
  }

  .tone-up {
    color: var(--up);
  }

  .tone-down {
    color: var(--down);
  }

  .tone-none,
  .tone-flat {
    color: var(--ink3);
  }

  .mono {
    font-family: var(--f-mono);
  }

  .foot {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }

  /* 폰 순위(넓은 화면에서는 그려지지 않는다). */
  .cap {
    font-size: var(--fs-aux);
    color: var(--ink3);
  }

  .prows {
    border-top: 1px solid var(--line);
  }

  .prows :global(.row:last-child) {
    border-bottom: 0;
  }

  .pall {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 100%;
    min-height: 44px;
    border-top: 1px solid var(--line);
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .psh {
    font-size: var(--fs-h2);
    font-weight: 600;
  }

  .psh span {
    margin-left: 6px;
    font-size: var(--fs-aux);
    font-weight: 400;
    color: var(--ink3);
  }

  .psb {
    display: grid;
    padding: 0 16px 24px;
  }

  .psb .foot {
    margin-top: 12px;
  }

  @media (max-width: 760px) {
    .ladder {
      --fs-12: var(--fs-aux);
    }

    h3 span {
      font-size: var(--fs-aux);
    }

    /* 정렬 고르기 = 누름 높이 44px · 글자 16px(iOS 확대 방지) · 걸친 종목만 = 44px. */
    select {
      height: 44px;
      font-size: 16px;
    }

    .only {
      min-height: 44px;
    }
  }
</style>
