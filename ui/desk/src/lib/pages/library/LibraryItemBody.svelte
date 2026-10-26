<script lang="ts">
  /**
   * 자료 한 건의 본문 — 리포트(`ui.report_library.v1` 행) 또는 지식(`ui.knowledge.v1` 항목). P-13 서랍(AtlasItemDrawer)과 자료실 읽기 칸(LibraryPage,
   * 2026-10-21 정보구조 v2)이 같은 본문을 쓴다. 값은 서버 그대로.
   * 2026-10-26 정민님 폰 점검: 값이 없는 칸(증권사 · 발간일 · 목표가 · 의견 · 요약)은 줄째 뺀다 — "찾지 못했습니다" 같은 추출기 사유 문장 ·
   * 파일 이름 · 보관 경로 · 해시 · 추출기 이름 · 요약 모델 이름은 보이지 않는다. 원문은 주소 대신 "원문 열기" 링크.
   * 폰(≤ 760px, 10-26): 칸 이름 | 값 한 줄씩(두 칸 나란히 대신) · 글자 13px 이상 · 원문 열기 44px.
   */
  import type { KnowledgeItem, ReportRecord } from '../../data/atlas';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import Term from '../../widgets/Term.svelte';

  /** `roomy` = 자료실 읽기 칸(본문 16px · 넓은 줄 간격). 서랍은 기본(13px). */
  let { record = null, item = null, roomy = false }: { record?: ReportRecord | null; item?: KnowledgeItem | null; roomy?: boolean } = $props();

  const isUrl = (s: string | null | undefined): s is string => !!s && /^https?:\/\//.test(s);
</script>

<div class="body" class:roomy>
{#if record}
    <div class="meta">
      {#if record.symbol}<div><b>종목</b><span>{record.name ?? record.symbol} <span class="m mu">{record.symbol}</span>{#if record.symbol_confidence !== 'HIGH'} <span class="mu"><Term domain="symbolConfidence" code={record.symbol_confidence} /></span>{/if}</span></div>{/if}
      <div><b>종류</b><span><Term domain="docKind" code={record.doc_kind} /></span></div>
      {#if record.broker}<div><b>증권사</b><span>{record.broker}</span></div>{/if}
      {#if record.published_date}<div><b>발간</b><span class="m">{record.published_date}</span></div>{/if}
      {#if record.target_price_krw !== null}<div><b>목표가</b><span class="m">{record.target_price_krw.toLocaleString('ko-KR')}원</span></div>{/if}
      {#if record.opinion}<div><b>의견</b><span>{record.opinion}</span></div>{/if}
      {#if !record.symbol && record.symbol_candidates.length}<div class="wide"><b>종목 후보</b><span class="m">{record.symbol_candidates.join(', ')}</span></div>{/if}
    </div>

    {#if record.summary}
      {@const s = record.summary}
      <h3>요약</h3>
      <p class="thesis">{s.thesis}</p>
      {#if s.key_points.length}<ul class="pts">{#each s.key_points as t, i (i)}<li>{t}</li>{/each}</ul>{/if}
      {#if s.key_metrics.length}<h4>수치</h4><ul class="pts">{#each s.key_metrics as t, i (i)}<li class="m-ish">{t}</li>{/each}</ul>{/if}
      {#if s.risks.length}<h4>위험</h4><ul class="pts">{#each s.risks as t, i (i)}<li>{t}</li>{/each}</ul>{/if}
      {#if s.target_basis || s.keywords.length || record.strategy_proposal_ids.length}
        <dl class="fp">
          {#if s.target_basis}<dt>목표가 근거</dt><dd>{s.target_basis}</dd>{/if}
          {#if s.keywords.length}<dt>키워드</dt><dd>{s.keywords.join(' · ')}</dd>{/if}
          {#if record.strategy_proposal_ids.length}<dt>맞는 전략</dt><dd>{record.strategy_proposal_ids.map((id) => say('strategy', id)).join(' · ')}</dd>{/if}
        </dl>
      {/if}
    {/if}

    <dl class="fp src">
      {#if isUrl(record.source_url)}<dt>원문</dt><dd><a href={record.source_url} target="_blank" rel="noopener noreferrer">원문 열기 ↗</a></dd>{/if}
      {#if record.full_text_chars !== null}<dt>분량</dt><dd>{record.full_text_chars.toLocaleString('ko-KR')}자</dd>{/if}
      {#if record.registered_at}<dt>등록</dt><dd class="m">{kstStamp(record.registered_at, now.ms)}</dd>{/if}
    </dl>
{:else if item}
    <div class="meta">
      <div><b>종류</b><span><Term domain="knowledgeKind" code={item.kind} /></span></div>
      {#if item.symbol}<div><b>종목</b><span>{item.name ?? item.symbol} <span class="m mu">{item.symbol}</span></span></div>{/if}
      {#if item.sector}<div><b>섹터</b><span>{item.sector}</span></div>{/if}
      {#if item.published_date}<div><b>원자료</b><span class="m">{item.published_date}</span></div>{/if}
      {#if item.tags.length}<div class="wide"><b>태그</b><span>{item.tags.join(' · ')}</span></div>{/if}
    </div>
    <h3>내용</h3>
    <p class="pre">{item.content}</p>
    <dl class="fp src">
      {#if isUrl(item.source)}<dt>원문</dt><dd><a href={item.source} target="_blank" rel="noopener noreferrer">원문 열기 ↗</a></dd>{/if}
      {#if item.registered_at}<dt>등록</dt><dd class="m">{kstStamp(item.registered_at, now.ms)}</dd>{/if}
    </dl>
{/if}
</div>

<style>
  .body {
    min-width: 0;
  }
  .m {
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
  }
  .mu {
    color: var(--ink3);
  }
  .meta {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px 16px;
    padding: 0 0 12px;
    border-bottom: 1px solid var(--line);
    font-size: 13px;
  }
  .meta > div {
    display: grid;
    grid-template-columns: 52px minmax(0, 1fr);
    gap: 8px;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .meta .wide {
    grid-column: 1 / -1;
  }
  .meta b {
    font-weight: 400;
    color: var(--ink3);
  }
  h3 {
    margin: 14px 0 6px;
    font-size: 13px;
    font-weight: 600;
  }
  h4 {
    margin: 8px 0 2px;
    font-size: 12px;
    font-weight: 500;
    color: var(--ink3);
  }
  .thesis {
    margin: 0 0 6px;
    font-size: 14px;
  }
  .pts {
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: 13px;
  }
  .pts li {
    padding: 4px 0;
    border-bottom: 1px solid var(--line);
    overflow-wrap: anywhere;
  }
  .m-ish {
    font-variant-numeric: tabular-nums;
  }
  .fp {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 4px 14px;
    margin: 8px 0 0;
    font-size: 12.5px;
  }
  .fp.src {
    margin-top: 12px;
  }
  .fp dt {
    color: var(--ink3);
    white-space: nowrap;
  }
  .fp dd {
    margin: 0;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .fp a {
    color: var(--ink2);
  }
  .fp a:hover {
    color: var(--pt);
  }
  .pre {
    margin: 0;
    white-space: pre-wrap;
    font-size: 13px;
  }
  .roomy .meta,
  .roomy .pts,
  .roomy .pre {
    font-size: 15px;
  }
  .roomy .thesis {
    font-size: 17px;
    line-height: 1.6;
    color: var(--ink);
  }
  .roomy .pre {
    max-width: 68ch;
    line-height: 1.75;
    color: var(--ink2);
  }
  .roomy h3 {
    margin: 24px 0 6px;
    font-size: 16px;
    font-weight: 500;
  }
  .roomy .fp {
    font-size: 13px;
  }
  @media (max-width: 760px) {
    .meta {
      grid-template-columns: minmax(0, 1fr);
    }
    .meta > div {
      grid-template-columns: 64px minmax(0, 1fr);
    }
    h4 {
      font-size: 13px;
    }
    .fp,
    .roomy .fp {
      font-size: 14px;
    }
    .fp a {
      display: inline-flex;
      align-items: center;
      min-height: 44px;
    }
    .roomy h4 {
      font-size: 14px;
    }
  }
</style>
