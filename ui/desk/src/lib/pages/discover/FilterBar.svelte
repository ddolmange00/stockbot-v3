<script lang="ts">
  /**
   * 후보 목록 위 필터 드롭다운(§17.1, 2026-09-27 대표님 "필터 버튼이 쭉 배치돼 정신없다 → 후보 위쪽에 드롭다운").
   * 시장 + 서버가 센 면(`facets` — 스캔 전략 · 진입 대기 · 등급 · 시나리오 정합 · 후보 유형 · 등급 근거 축 · 섹터 · 편입 경로)을
   * 칸마다 하나씩 고른다. 수는 서버 값, 거르기는 행을 빼기만 한다(순서 그대로). 값이 하나뿐인 칸(전부 "값 없음" 등)은 그리지 않는다.
   */
  import type { DiscoverMarket, Facet } from '../../data/discover';
  import { say, type Domain } from '../../glossary';
  import { FACET_KEYS, setFacet, type FacetKey, type FacetSelection } from './view';

  let {
    market,
    counts,
    facets,
    selection,
    onmarket,
    onchange,
  }: {
    market: DiscoverMarket;
    counts: Record<DiscoverMarket, { scan: number | null; runner: number | null }> | null;
    facets: Partial<Record<FacetKey, Facet[]>> | null;
    selection: FacetSelection;
    onmarket: (m: DiscoverMarket) => void;
    onchange: (next: FacetSelection) => void;
  } = $props();

  const LABEL: Record<FacetKey, string> = {
    scan_strategy: '스캔 전략',
    entry_strategy: '진입 대기',
    grade: '등급',
    match_status: '시나리오 정합',
    candidate_type: '후보 유형',
    axis_hit: '등급 근거 축',
    sector_flag: '섹터',
    origin: '편입 경로',
  };
  const DOMAIN: Record<FacetKey, Domain | null> = {
    scan_strategy: 'strategy',
    entry_strategy: 'strategy',
    grade: null,
    match_status: 'matchStatus',
    candidate_type: 'strategy',
    axis_hit: 'axis',
    sector_flag: 'sectorFlag',
    origin: 'origin',
  };
  const NULL_KEY = '∅';
  /** 폰에서 면 드롭다운을 펼쳤는가(PC 는 늘 한 줄로 보인다). */
  let open = $state(false);

  function optionText(key: FacetKey, f: Facet): string {
    const dom = DOMAIN[key];
    const name = f.code === null ? '값 없음' : dom ? say(dom, f.code) : f.code;
    return `${name} (${f.count})`;
  }

  function current(key: FacetKey): string {
    const picked = selection[key];
    if (!picked || picked.length === 0) return '';
    return picked[0] === null ? NULL_KEY : picked[0];
  }

  function pick(key: FacetKey, value: string) {
    onchange(setFacet(selection, key, value === '' ? undefined : value === NULL_KEY ? null : value));
  }

  function marketText(m: DiscoverMarket): string {
    const c = counts?.[m];
    const word = m === 'KR' ? '국장' : '미장';
    return c?.scan != null ? `${word} (${c.scan})` : word;
  }

  const shown = $derived(FACET_KEYS.filter((k) => (facets?.[k]?.length ?? 0) > 1 || current(k) !== ''));
  const active = $derived(FACET_KEYS.filter((k) => current(k) !== '').length);
</script>

<div class="filters" role="group" aria-label="후보 거르기">
  <label class="f">
    <span>시장</span>
    <select value={market} onchange={(e) => onmarket((e.currentTarget as HTMLSelectElement).value as DiscoverMarket)}>
      <option value="KR">{marketText('KR')}</option>
      <option value="US">{marketText('US')}</option>
    </select>
  </label>
  <button type="button" class="toggle" aria-expanded={open} onclick={() => (open = !open)}>거르기{active ? ` ${active}` : ''} {open ? '접기' : '펼치기'}</button>
  <div class="rest" class:collapsed={!open}>
  {#each shown as key (key)}
    <label class="f" class:on={current(key) !== ''}>
      <span>{key === 'entry_strategy' && market === 'US' ? '플레이북' : LABEL[key]}</span>
      <select value={current(key)} onchange={(e) => pick(key, (e.currentTarget as HTMLSelectElement).value)}>
        <option value="">전체</option>
        {#each facets?.[key] ?? [] as f (f.code ?? NULL_KEY)}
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
