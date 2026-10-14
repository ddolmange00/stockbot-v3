<script lang="ts">
  /**
   * 흐름 지도 순위 — 지금 단계 항목을 서버 값으로 정렬(값의 순서일 뿐 점수 아님). 옛 시장 지도의 "업종 범례"를 대신한다.
   * 한 번 누름 = 선택(그래프와 같은 선택) · → = 안으로(종목이면 종목분석). 종목 단계는 전부 싣는다(그래프는 시총 큰 일부만).
   */
  import { mcapText } from '../view';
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
    onsort,
    onselect,
    ondive,
  }: {
    view: LevelView;
    items: FlowItem[];
    axes: Axes;
    window: number;
    sel: string | null;
    sort: SortKey;
    mcapUnit: string;
    botCodes: ReadonlySet<string>;
    onsort: (s: SortKey) => void;
    onselect: (key: string) => void;
    ondive: (key: string) => void;
  } = $props();

  const KIND = { MARKET: '섹터', SECTOR: '분야', FIELD: '종목' } as const;
  const words = $derived(axisWords(axes));
  const tone = (v: number | null) => (v === null ? 'none' : v > 0.0049 ? 'up' : v < -0.0049 ? 'down' : 'flat');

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
  <div class="cols" aria-hidden="true"><span></span><span>이름</span><span>{words.x}</span><span>{words.y}</span><span>사분면</span><span></span></div>
  <ol bind:this={list}>
    {#each items as it, i (it.key)}
      {@const c = coords(it, axes)}
      {@const q = quadrantAt(it, axes)}
      {@const n = streakAt(it, axes)}
      <li data-key={it.key} aria-current={it.key === sel}>
        <button type="button" class="row" onclick={() => onselect(it.key)}>
          <span class="rk tnum">{i + 1}</span>
          <span class="nm">
            <b>{it.name}</b>
            <small>
              {#if it.code}<span class="mono">{it.code}</span> · {/if}{it.shareBp !== null ? `비중 ${shareText(it.shareBp)}` : (mcapText(it.mcap, mcapUnit) ?? '시총 없음')}{it.count !== null ? ` · ${it.count.toLocaleString('ko-KR')}종목` : ''}{it.code && botCodes.has(it.code) ? ' · 후보·보유' : ''}{it.spans.length ? ` · 걸침 ${it.spans.length}` : ''}
            </small>
          </span>
          <span class="v tnum tone-{tone(c.x)}" title={coordBlank(it, axes, 'x') ?? undefined}>{coordText(c.x, axes) ?? '—'}</span>
          <span class="v tnum tone-{tone(c.y)}" title={coordBlank(it, axes, 'y') ?? undefined}>{coordText(c.y, axes, 'y') ?? '—'}</span>
          <span class="q q-{q ?? 'none'}" title={n !== null ? `${n}거래일째` : undefined}>{q ? quadrantWords(q, axes).name : '—'}{#if n !== null}<small class="tnum">{n}일</small>{/if}</span>
        </button>
        <button type="button" class="go" aria-label="{it.name} {it.kind === 'INSTRUMENT' ? '종목분석' : '안으로'}" onclick={() => ondive(it.key)}>→</button>
      </li>
    {/each}
  </ol>
  <p class="foot">{axes.fund ? '비중 변화 부호' : `${window}세션`} 색 기준 · 값은 서버 계산({axes.fund ? `비중 변화 %p · 가격 뺀 순매수 % · ${axes.fund.quarters[Math.round(axes.fund.t)] ?? ''}` : axes.rot ? `상대 추세·추세 변화 100 기준 · ${axes.rot.dates[Math.round(axes.rot.t)] ?? ''}` : '부모 대비 %p'}){axes.rot ? ' · 사분면 옆 = 그 사분면에 머문 거래일' : ''} · 한 번 누름 = 선택 · → = {view.level === 'FIELD' ? '종목분석' : '안으로'}</p>
</div>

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

  .cols span:nth-child(n + 3) {
    text-align: right;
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
    font-size: 10.5px;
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
</style>
