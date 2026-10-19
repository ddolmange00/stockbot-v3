<script lang="ts">
  /**
   * 러너 후보 목록 위 거르기 칩 줄(정민님 10-19 확정 시안 — 칸마다 라벨 한 줄, 고른 칩 = 잉크 면).
   * 시장 + 러너 행의 서버 값(상태 · 진입 단계 · 패키지 · 발견 축 · 등급 문서)을 칸마다 하나씩 고른다. 값 목록과 그 행 수는 지금 받은
   * 행을 세기만 한 것이고, 거르기는 행을 빼기만 한다(서버 순서 그대로). 값이 하나뿐인 칸은 그리지 않는다.
   */
  import type { DiscoverMarket } from '../../data/discover';
  import type { RunnerCandidateRow } from '../../data/runtime';
  import { say, type Domain } from '../../glossary';
  import { FILTER_KEYS, gradeKeyText, setFilter, type FilterKey, type FilterOption, type FilterSelection } from './view';

  let {
    market,
    counts,
    options,
    rows,
    selection,
    onmarket,
    onchange,
  }: {
    market: DiscoverMarket;
    counts: Record<DiscoverMarket, { runner: number | null }> | null;
    options: Record<FilterKey, FilterOption[]>;
    /** 등급 칸의 원인 글자를 찾을 행(지금 시장의 러너 행). */
    rows: readonly RunnerCandidateRow[];
    selection: FilterSelection;
    onmarket: (m: DiscoverMarket) => void;
    onchange: (next: FilterSelection) => void;
  } = $props();

  const LABEL: Record<FilterKey, string> = {
    state: '상태',
    entry_state: '진입 단계',
    strategy: '패키지',
    axis: '발견 축',
    grade: '등급',
  };
  const DOMAIN: Record<FilterKey, Domain | null> = {
    state: 'candidateState',
    entry_state: 'entryState',
    strategy: 'strategy',
    axis: 'discoveryAxis',
    grade: null,
  };
  const NULL_KEY = '∅';
  /** 폰에서 거르기 드롭다운을 펼쳤는가(PC 는 늘 한 줄로 보인다). */
  let open = $state(false);

  function optionText(key: FilterKey, f: FilterOption): string {
    const dom = DOMAIN[key];
    const name =
      f.code === null
        ? key === 'entry_state'
          ? '진입 단계 없음'
          : '값 없음'
        : key === 'grade'
          ? gradeKeyText(f.code, rows)
          : dom
            ? say(dom, f.code, f.code)
            : f.code;
    return `${name} (${f.count})`;
  }

  function current(key: FilterKey): string {
    const picked = selection[key];
    if (!picked || picked.length === 0) return '';
    return picked[0] === null ? NULL_KEY : picked[0];
  }

  function pick(key: FilterKey, value: string) {
    onchange(setFilter(selection, key, value === '' ? undefined : value === NULL_KEY ? null : value));
  }

  function marketText(m: DiscoverMarket): string {
    const c = counts?.[m];
    const word = m === 'KR' ? '국장' : '미장';
    return c?.runner != null ? `${word} (${c.runner})` : word;
  }

  const shown = $derived(FILTER_KEYS.filter((k) => options[k].length > 1 || current(k) !== ''));
  const active = $derived(FILTER_KEYS.filter((k) => current(k) !== '').length);
</script>

<!-- 칩 줄(정민님 10-19 확정 시안 — 칸마다 라벨 · 전체 · 값(행 수)). 폰은 접어 둔다. -->
<div class="filters" role="group" aria-label="러너 후보 거르기">
  <div class="fl" role="group" aria-label="시장">
    <span class="lb">시장</span>
    {#each ['KR', 'US'] as const as m (m)}
      <button type="button" class="ch" aria-pressed={market === m} onclick={() => onmarket(m)}>{marketText(m)}</button>
    {/each}
    {#if shown.length}
      <button type="button" class="toggle" aria-expanded={open} onclick={() => (open = !open)}>거르기{active ? ` ${active}` : ''}</button>
    {/if}
  </div>
  <div class="rest" class:collapsed={!open}>
    {#each shown as key (key)}
      <div class="fl" role="group" aria-label={LABEL[key]}>
        <span class="lb">{LABEL[key]}</span>
        <button type="button" class="ch" aria-pressed={current(key) === ''} onclick={() => pick(key, '')}>전체</button>
        {#each options[key] as f (f.code ?? NULL_KEY)}
          {@const v = f.code ?? NULL_KEY}
          <button type="button" class="ch" aria-pressed={current(key) === v} onclick={() => pick(key, current(key) === v ? '' : v)}>{optionText(key, f)}</button>
        {/each}
      </div>
    {/each}
    {#if active}
      <button type="button" class="clear" onclick={() => onchange({})}>필터 초기화</button>
    {/if}
  </div>
</div>

<style>
  .filters {
    display: grid;
    gap: 4px;
  }

  .rest {
    display: contents;
  }

  .fl {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px;
  }

  .lb {
    width: 5.2em;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .ch {
    height: 26px;
    padding: 0 10px;
    border: 0;
    border-radius: 999px;
    background: none;
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink2);
    cursor: pointer;
    transition: background-color var(--dur-hover) var(--ease);
  }

  .ch:hover {
    background: var(--s2);
  }

  .ch[aria-pressed='true'] {
    background: var(--ink);
    color: var(--bg);
    font-weight: 600;
  }

  .ch:focus-visible,
  .clear:focus-visible,
  .toggle:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  .toggle {
    display: none;
  }

  .clear {
    justify-self: start;
    padding: 4px 0;
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink2);
    background: none;
    border: 0;
    cursor: pointer;
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  @media (max-width: 760px) {
    .toggle {
      display: block;
      margin-left: auto;
      height: 26px;
      padding: 0 10px;
      font: inherit;
      font-size: var(--fs-13);
      color: var(--ink2);
      background: var(--s2);
      border: 0;
      border-radius: 999px;
      cursor: pointer;
    }

    .rest {
      display: grid;
      gap: 4px;
    }

    .rest.collapsed {
      display: none;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .ch {
      transition: none;
    }
  }
</style>
