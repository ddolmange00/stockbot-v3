<script lang="ts">
  /**
   * 폰 차트의 셋업(시안 ChartM — 2026-10-25 정민님 승인 캔버스): 차트 아래 한 줄 = 진입선에 가장 가까운 셋업(서버 `entry_dist_atr` 순) ·
   * [셋업 N · 지난 M]. 누르면 유리 아래 시트(Sheet — 시트 곡선, 끌어 닫기 1:1 · 속도 이어받기)가 올라오고, 셋업 카드가 가로로 한 장씩
   * 맞물려 넘어간다(scroll-snap). 카드의 [차트에 표시]를 누르면 차트의 E/X/H 선이 그 셋업으로 옮겨 간다(setupFocus).
   * 값 · 상태 · 순서의 기준은 모두 서버 값(셋업 상태 · 진입선까지 ATR) — 화면은 판정 · 설명 문장을 만들지 않는다.
   */
  import type { SetupItem, SetupOverlay } from '../../../data/setups';
  import { say } from '../../../glossary';
  import Sheet from '../../../shell/Sheet.svelte';
  import Segmented from '../../../widgets/Segmented.svelte';
  import { SETUP_STATE_SHORT, faded, itemKey, setupAge, setupBotCell } from '../setups';
  import { numberText } from '../view';

  let {
    setups,
    selected,
    onpick,
  }: {
    setups: SetupOverlay | null;
    /** 차트에 그리는 셋업(`itemKey`). */
    selected: string | null;
    onpick: (item: SetupItem) => void;
  } = $props();

  const items = $derived(setups?.items ?? []);
  /** 살아 있는 셋업 — 진입선까지 ATR 이 작은 순(서버 값, 값 없는 셋업은 서버 순서대로 뒤에). */
  const live = $derived(
    items
      .filter((it) => !faded(it))
      .map((it, i) => ({ it, i }))
      .sort((a, b) => {
        const da = a.it.entry_dist_atr === null ? Infinity : Math.abs(a.it.entry_dist_atr);
        const db = b.it.entry_dist_atr === null ? Infinity : Math.abs(b.it.entry_dist_atr);
        return da - db || a.i - b.i;
      })
      .map((x) => x.it),
  );
  const past = $derived(items.filter((it) => faded(it)));
  const nearest = $derived(live[0] ?? null);

  let open = $state(false);
  let tab = $state<'live' | 'past'>('live');
  const list = $derived(tab === 'live' ? live : past);
  const lv = (v: number | null) => (v === null ? '—' : numberText(v));

  function show(t: 'live' | 'past') {
    tab = t;
    open = true;
  }
</script>

{#if setups?.items}
  <div class="mbar">
    <button type="button" class="near press" onclick={() => show('live')}>
      <span class="k">{nearest ? '진입선에 가장 가까운 셋업' : '살아 있는 셋업 없음'}</span>
      {#if nearest}
        <span class="v">{say('setup', nearest.setup, nearest.setup)} · {SETUP_STATE_SHORT[nearest.state]}</span>
      {/if}
      {#if nearest?.entry_dist_atr !== null && nearest?.entry_dist_atr !== undefined}<span class="d tnum">{numberText(nearest.entry_dist_atr)} ATR</span>{/if}
    </button>
    <button type="button" class="count press" aria-haspopup="dialog" onclick={() => show(live.length ? 'live' : 'past')}>
      셋업 {live.length} · 지난 {past.length}
      <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6 15l6-6 6 6" /></svg>
    </button>
  </div>

  <Sheet {open} onclose={() => (open = false)} label="셋업">
    {#snippet head()}
      <div class="sh">
        <Segmented label="셋업 구분" options={[{ id: 'live', label: `유효 ${live.length}` }, { id: 'past', label: `지난 ${past.length}` }]} value={tab} onchange={(v) => (tab = v as 'live' | 'past')} />
        <span class="meta">{tab === 'live' ? '진입선 가까운 순' : '서버 순서'}{setups.judged_through ? ` · ${setups.judged_through.slice(5)} 판정` : ''}</span>
      </div>
    {/snippet}
    {#if list.length}
      <div class="cards" role="list">
        {#each list as it (itemKey(it))}
          {@const on = itemKey(it) === selected}
          {@const ended = faded(it)}
          {@const cell = setupBotCell(it, setups.runner_source ?? null)}
          <article class="card" class:on role="listitem">
            <div class="ch">
              <div class="cn">
                <h3>{say('setup', it.setup, it.setup)}</h3>
                <span class="fam">{say('setupTiming', it.timing, it.timing)}{setupAge(it) ? ` · ${setupAge(it)}` : ''}</span>
              </div>
              <span class="st" class:ended>{SETUP_STATE_SHORT[it.state]}{it.state_at ? ` ${it.state_at.slice(5, 10)}` : ''}</span>
            </div>
            <dl class="lv tnum">
              <div><dt>진입</dt><dd>{lv(it.entry)}</dd></div>
              <div><dt>무효</dt><dd>{lv(it.invalidation)}</dd></div>
              <div><dt>손절</dt><dd>{lv(it.hard_stop)}</dd></div>
            </dl>
            <p class="bot">{#if it.entry_dist_atr !== null}진입선까지 {numberText(it.entry_dist_atr)} ATR · {/if}{cell.text}</p>
            {#if !ended}
              <button type="button" class="show press" class:on aria-pressed={on} onclick={() => onpick(it)}>{on ? '차트에 표시 중' : '차트에 표시'}</button>
            {/if}
          </article>
        {/each}
      </div>
    {:else}
      <p class="empty">{tab === 'live' ? '살아 있는 셋업 없음' : '무효 · 만료된 셋업 없음'}</p>
    {/if}
  </Sheet>
{/if}

<style>
  /* 폰에서만(넓은 화면은 오른쪽 셋업 패널이 같은 일을 한다). */
  .mbar {
    display: none;
  }

  @media (max-width: 760px) {
    .mbar {
      display: flex;
      align-items: stretch;
      gap: 8px;
      border-top: 1px solid var(--line);
      border-bottom: 1px solid var(--line);
    }
  }

  .near {
    flex: 1;
    min-width: 0;
    min-height: 56px;
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-content: center;
    column-gap: 12px;
    text-align: left;
    padding: 6px 0;
  }

  .near .k {
    grid-column: 1;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .near .v {
    grid-column: 1;
    font-size: 15px;
    overflow-wrap: anywhere;
  }

  .near .d {
    grid-column: 2;
    grid-row: 1 / span 2;
    align-self: center;
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .count {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-height: 44px;
    padding: 0 4px 0 12px;
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
    border-left: 1px solid var(--line);
  }

  .sh {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
  }

  .meta {
    margin-left: auto;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  /* 카드 가로 줄 — 한 장씩 가운데로 맞물린다. 카드 폭 = 화면 − 양옆에 다음 카드가 보일 만큼. */
  .cards {
    display: flex;
    gap: 12px;
    overflow-x: auto;
    overscroll-behavior-x: contain;
    scroll-snap-type: x mandatory;
    scroll-padding: 0 24px;
    padding: 4px 24px 16px;
    scrollbar-width: none;
  }

  .cards::-webkit-scrollbar {
    display: none;
  }

  .card {
    flex: none;
    width: min(300px, calc(100vw - 72px));
    scroll-snap-align: center;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 14px;
    border-radius: var(--r-overlay);
    background: var(--s1);
    border: 1px solid var(--line);
    transition:
      border-color var(--dur-drop) var(--ease-color),
      transform var(--dur-drop) var(--ease-out);
  }

  .card.on {
    border-color: var(--pt);
    transform: translateY(calc(-2px * var(--m-shift)));
  }

  .ch {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 8px;
  }

  .cn {
    display: grid;
    min-width: 0;
  }

  h3 {
    font-size: 15px;
    font-weight: 600;
  }

  .fam {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .st {
    flex: none;
    font-size: var(--fs-12);
    color: var(--ink);
  }

  .st.ended {
    color: var(--ink3);
  }

  .lv {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 8px;
    margin: 0;
  }

  .lv dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .lv dd {
    margin: 0;
    font-size: var(--fs-14);
  }

  .bot {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .show {
    margin-top: auto;
    height: 44px;
    border-radius: var(--r-panel);
    background: var(--ink);
    color: var(--bg);
    font-size: var(--fs-14);
    font-weight: 600;
  }

  .show.on {
    background: var(--pt);
    color: #fff;
  }

  .empty {
    padding: 16px 24px 24px;
    font-size: var(--fs-14);
    color: var(--ink3);
  }
</style>
