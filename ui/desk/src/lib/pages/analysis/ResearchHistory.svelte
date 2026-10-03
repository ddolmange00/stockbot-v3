<script lang="ts">
  import type { InstrumentRequest } from '../../data/instrument';
  import { InstrumentQuery } from './query.svelte';
  import CompanyMacroReview from './CompanyMacroReview.svelte';
  import Section from '../auto/Section.svelte';
  import { kstShort } from './view';

  let { market, symbol }: { market: 'KR' | 'US'; symbol: string } = $props();
  type Request = Extract<InstrumentRequest, { kind: 'researchHistory' }>;
  const index = new InstrumentQuery<Request>(), selection = new InstrumentQuery<Request>();
  let opened = $state(false), offset = $state(0), revision = $state<string | null>(null);
  const pageRequest = $derived<Request>({ kind: 'researchHistory', market, symbol, offset });
  const selectionRequest = $derived<Request | null>(revision ? { kind: 'researchHistory', market, symbol, revision } : null);
  $effect(() => { index.set(opened ? pageRequest : null); return () => index.set(null); });
  $effect(() => { selection.set(opened ? selectionRequest : null); return () => selection.set(null); });
  const page = $derived(index.state.env?.data ?? null);
  const selected = $derived(selection.state.env?.data.selected ?? null);
  const lines = (value: unknown): string[] => Array.isArray(value) ? value.filter((row): row is string => typeof row === 'string') : [];
  const sections = [
    ['executive_summary', '당시 요약'], ['investment_thesis', '유리한 근거'], ['bear_case', '반대 근거'],
    ['catalysts', '당시 촉매'], ['risks', '당시 위험 설명'], ['monitoring_plan', '다음 확인 조건'], ['data_gaps', '당시 자료 부족'],
  ] as const;
  const captureTime = (ns: string) => new Date(Number(BigInt(ns) / 1_000_000n)).toISOString();
</script>

<Section id="research-history" eyebrow="RESEARCH · HISTORY" title="보존된 연구 원문">
  <details ontoggle={(event) => { opened = event.currentTarget.open; }}>
    <summary>당시 설명과 입력 조건의 원 판본 보기</summary>
    <p class="scope">보존된 원문만 조회합니다. 캡처는 실제 게시·선정·주문 또는 수익 효과의 증거가 아닙니다. 현재 입력으로 과거 설명을 채우지 않습니다.</p>
    {#if index.state.error}
      <p class="error">이력 조회 실패 · {index.state.error.message}{index.state.env ? ' · 아래 목록은 직전 검증 때 받은 이력입니다.' : ''}</p>
    {/if}
    {#if index.state.pending}<p class="dim" role="status">보존 이력을 읽는 중</p>{/if}
    <button disabled={index.state.pending} onclick={() => index.reload(pageRequest)}>이력 다시 조회</button>
    {#if page}
      <p class="dim">전체 {page.total}건 · 앞선 {page.skipped}건 · 표시 {page.shown}건 · 뒤 {page.remaining}건. 목록 순서는 캡처 시각 기준입니다.</p>
      {#if page.total === 0}<p class="dim">보존된 이력이 없습니다. 예전 캐시와 과거 입력을 소급 복원한 결과는 아닙니다.</p>{/if}
      <ul class="records">
        {#each page.records as row (row.sha)}
          <li>
            <p>분석 기준 {kstShort(row.cutoff)} · 캡처 {kstShort(captureTime(row.captureNs))}</p>
            <p class="dim">{row.captureMode === 'GENERATED_BEFORE_PUBLICATION' ? '게시 전 생성물 캡처' : '교체 직전 캐시 캡처'}</p>
            <details><summary>원 판본과 보존 근거</summary><dl>
              <div><dt>원 분석</dt><dd>{row.analysisId}</dd></div><div><dt>원 규칙 판본</dt><dd>{row.revision}</dd></div>
              <div><dt>원문 내용 주소</dt><dd class="code">{row.sha}</dd></div><div><dt>캡처 ns 원값</dt><dd>{row.captureNs}</dd></div>
            </dl></details>
            <button aria-pressed={revision === row.sha} onclick={() => { revision = row.sha; }}>이 원문 선택</button>
          </li>
        {/each}
      </ul>
      <div class="paging">
        <button disabled={offset === 0 || index.state.pending} onclick={() => { offset = Math.max(0, offset - 100); }}>앞 페이지</button>
        <button disabled={page.nextOffset === null || index.state.pending} onclick={() => { if (page?.nextOffset !== null && page?.nextOffset !== undefined) offset = page.nextOffset; }}>다음 페이지</button>
      </div>
    {/if}
    {#if selection.state.error}
      <p class="error">선택 원문 조회 실패 · {selection.state.error.message}. 최신 캐시로 대체하지 않습니다.</p>
      {#if selectionRequest}<button onclick={() => { if (selectionRequest) selection.reload(selectionRequest); }}>선택 원문 다시 조회</button>{/if}
    {/if}
    {#if selection.state.pending}<p class="dim" role="status">선택한 원 판본을 읽는 중</p>{/if}
    {#if selected}
      <article class="selected">
        <h3>선택한 당시 설명 · 원문</h3>
        <p class="code">원문 {selected.record.sha}</p>
        {#if selection.state.error}<p class="error">아래 같은 원문은 직전 검증 때 받은 내용입니다. 이번 조회는 실패했습니다.</p>{/if}
        <p class="dim">분석 기준 {kstShort(selected.record.cutoff)} · 원 분석 {selected.record.analysisId}. 현재 분석과의 비교는 이 조회에서 수행하지 않았습니다.</p>
        <p class="dim">당시 설명을 현재 입력으로 재검증하거나 보정한 결과가 아닙니다.</p>
        {#if typeof selected.advice.headline === 'string'}<p>{selected.advice.headline}</p>{/if}
        {#each sections as [key, title] (key)}
          {@const rows = lines(selected.advice[key])}
          {#if rows.length}<h4>{title}</h4><ul>{#each rows as row, i (i)}<li>{row}</li>{/each}</ul>{/if}
        {/each}
        <CompanyMacroReview value={selected.macro} id="archived-company-macro" />
        <button disabled={selection.state.pending} onclick={() => { if (selectionRequest) selection.reload(selectionRequest); }}>이 원문 다시 확인</button>
        <details><summary>보존 설명의 공개 필드 · 입력 사실 제외 · 원문 bytes와 구분</summary><pre>{selected.publicDocument}</pre></details>
      </article>
    {/if}
  </details>
</Section>

<style>
  summary { cursor: pointer; padding: 8px 0; }
  .scope, .dim { color: var(--muted, #9499a3); }
  .error { color: var(--warn, #e5b36e); }
  .records { list-style: none; padding: 0; }
  .records > li, .selected { border-top: 1px solid var(--border, #30343b); padding: 12px 0; }
  button { padding: 6px 10px; font: inherit; cursor: pointer; }
  button[aria-pressed='true'] { outline: 1px solid currentColor; }
  button:disabled { cursor: default; opacity: .5; }
  .paging { display: flex; gap: 8px; }
  dl > div { display: grid; grid-template-columns: minmax(90px, 1fr) minmax(0, 3fr); gap: 12px; }
  dd { margin: 0; overflow-wrap: anywhere; }
  .code, pre { font-family: var(--font-mono, monospace); overflow-wrap: anywhere; }
  pre { white-space: pre-wrap; overflow-wrap: anywhere; font-size: 12px; }
</style>
