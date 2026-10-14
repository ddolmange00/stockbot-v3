<script lang="ts">
  /**
   * 러너 후보 목록 위 거르기 드롭다운(§17, 2026-09-27 대표님 "필터 버튼이 쭉 배치돼 정신없다 → 후보 위쪽에 드롭다운").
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

<div class="filters" role="group" aria-label="러너 후보 거르기">
  <label class="f">
    <span>시장</span>
    <select value={market} onchange={(e) => onmarket((e.currentTarget as HTMLSelectElement).value as DiscoverMarket)}>
      <option value="KR">{marketText('KR')}</option>
      <option value="US">{marketText('US')}</option>
    </select>
  </label>
  {#if shown.length}
    <button type="button" class="toggle" aria-expanded={open} onclick={() => (open = !open)}>거르기{active ? ` ${active}` : ''} {open ? '접기' : '펼치기'}</button>
  {/if}
  <div class="rest" class:collapsed={!open}>
    {#each shown as key (key)}
      <label class="f" class:on={current(key) !== ''}>
        <span>{LABEL[key]}</span>
        <select value={current(key)} onchange={(e) => pick(key, (e.currentTarget as HTMLSelectElement).value)}>
          <option value="">전체</option>
          {#each options[key] as f (f.code ?? NULL_KEY)}
            <option value={f.code ?? NULL_KEY}>{optionText(key, f)}</option>
          {/each}
        </select>
      </label>
    {/each}
    {#if active}
      <button type="button" class="clear" onclick={() => onchange({})}>거르기 풀기</button>
    {/if}
  </div>
</div>

<style>
  .filters {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: 8px 14px;
  }

  .rest {
    display: contents;
  }

  .toggle {
    display: none;
  }

  .f {
    display: grid;
    gap: 3px;
    min-width: 0;
  }

  .f > span {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .f.on > span {
    color: var(--ink);
  }

  select {
    max-width: 15em;
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink);
    background: var(--s1);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    padding: 4px 6px;
  }

  .f.on select {
    border-color: var(--line2);
    background: var(--s3);
    font-weight: 600;
  }

  .clear {
    padding: 4px 0;
    font-size: var(--fs-13);
    color: var(--ink2);
    background: none;
    border: 0;
    cursor: pointer;
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  @media (max-width: 640px) {
    .filters {
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }

    .toggle {
      display: block;
      align-self: end;
      padding: 5px 8px;
      font-size: var(--fs-13);
      color: var(--ink2);
      background: none;
      border: 1px solid var(--line2);
      border-radius: var(--r-chip);
      cursor: pointer;
    }

    .rest {
      display: grid;
      grid-column: 1 / -1;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: 8px 14px;
    }

    .rest.collapsed {
      display: none;
    }

    select {
      max-width: none;
      width: 100%;
    }
  }
</style>
