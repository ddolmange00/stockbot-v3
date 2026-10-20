<script lang="ts">
  /**
   * 자료 한 건의 본문 — 리포트(`ui.report_library.v1` 행) 또는 지식(`ui.knowledge.v1` 항목). P-13 서랍(AtlasItemDrawer)과 자료실 읽기 칸(LibraryPage,
   * 2026-10-21 정보구조 v2)이 같은 본문을 쓴다. 값은 서버 그대로, 없는 칸은 서버 사유.
   */
  import { NO_REASON } from '../../blank';
  import type { KnowledgeItem, ReportRecord } from '../../data/atlas';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Term from '../../widgets/Term.svelte';

  /** `roomy` = 자료실 읽기 칸(본문 16px · 넓은 줄 간격). 서랍은 기본(13px). */
  let { record = null, item = null, roomy = false }: { record?: ReportRecord | null; item?: KnowledgeItem | null; roomy?: boolean } = $props();
</script>

<div class="body" class:roomy>
{#if record}
    <ContractGap field="P-13 › 현재가 대비 · 이전 목표가" reason="ui.report_library.v1 에 현재가·이전 목표가 칸 없음" />
    <ContractGap field="P-13 › 추정 실적 표 · 쪽 표기 · 연결 지식" reason="리포트 요약에 표·쪽 위치·지식 연결 칸 없음" />
    <div class="meta">
      <div><b>종목</b><span>{#if record.symbol}{record.name ?? record.symbol} <span class="m mu">{record.symbol}</span>{:else}<span class="mu">{record.symbol_blank_reason ?? '종목 미매칭'}</span>{/if} <span class="mu"><Term domain="symbolConfidence" code={record.symbol_confidence} /></span></span></div>
      <div><b>종류</b><span><Term domain="docKind" code={record.doc_kind} /></span></div>
      <div><b>증권사</b><span>{#if record.broker}{record.broker}{:else}<span class="mu">{record.broker_blank_reason ?? NO_REASON}</span>{/if}</span></div>
      <div><b>발간</b><span>{#if record.published_date}<span class="m">{record.published_date}</span>{:else}<span class="mu">{record.published_date_blank_reason ?? NO_REASON}</span>{/if}</span></div>
      <div><b>목표가</b><span>{#if record.target_price_krw !== null}<span class="m">{record.target_price_krw.toLocaleString('ko-KR')}원</span>{:else}<span class="mu">{record.target_price_blank_reason ?? NO_REASON}</span>{/if}</span></div>
      <div><b>의견</b><span>{#if record.opinion}{record.opinion}{:else}<span class="mu">{record.opinion_blank_reason ?? NO_REASON}</span>{/if}</span></div>
      {#if record.symbol_candidates.length}<div class="wide"><b>종목 후보</b><span><span class="m">{record.symbol_candidates.join(', ')}</span></span></div>{/if}
    </div>

    <h3>요약 <span class="mu">로컬 모델{record.summary ? ` · ${record.summary.model}` : ''}{record.summary?.generated_at ? ` · ${kstStamp(record.summary.generated_at, now.ms)}` : ''}</span></h3>
    {#if record.summary}
      {@const s = record.summary}
      <p class="thesis">{s.thesis}</p>
      {#if s.key_points.length}<ul class="pts">{#each s.key_points as t, i (i)}<li>{t}</li>{/each}</ul>{/if}
      {#if s.key_metrics.length}<h4>수치</h4><ul class="pts">{#each s.key_metrics as t, i (i)}<li class="m-ish">{t}</li>{/each}</ul>{/if}
      {#if s.risks.length}<h4>위험</h4><ul class="pts">{#each s.risks as t, i (i)}<li>{t}</li>{/each}</ul>{/if}
      <dl class="fp">
        <dt>목표가 근거</dt><dd>{s.target_basis ?? NO_REASON}</dd>
        {#if s.keywords.length}<dt>키워드</dt><dd>{s.keywords.join(' · ')}</dd>{/if}
        {#if record.strategy_proposal_ids.length}<dt>전략 제안</dt><dd class="m">{record.strategy_proposal_ids.join(', ')}</dd>{:else if record.strategy_blank_reason}<dt>전략 제안</dt><dd class="mu">{record.strategy_blank_reason}</dd>{/if}
      </dl>
    {:else}
      <p class="mu">{record.summary_blank_reason ?? '요약 없음'}</p>
    {/if}

    <h3>파일</h3>
    <dl class="fp">
      <dt>원본</dt><dd>{record.source_file}</dd>
      <dt>보관 경로</dt><dd class="m">{record.processed_relpath ?? NO_REASON}</dd>
      {#if record.source_url}<dt>원문 주소</dt><dd><a href={record.source_url} target="_blank" rel="noopener noreferrer">{record.source_url}</a></dd>{/if}
      <dt>본문</dt><dd>{record.full_text_chars !== null ? `${record.full_text_chars.toLocaleString('ko-KR')}자 · ${record.extractor ?? '추출기 값 없음'}` : (record.text_blank_reason ?? NO_REASON)}</dd>
      <dt>sha256</dt><dd class="m">{record.file_sha256}</dd>
      <dt>등록</dt><dd class="m">{record.registered_at ? kstStamp(record.registered_at, now.ms) : (record.registered_at_blank_reason ?? '시각 없음')}</dd>
    </dl>
{:else if item}
    <div class="meta">
      <div><b>종류</b><span><Term domain="knowledgeKind" code={item.kind} /></span></div>
      {#if item.symbol}<div><b>종목</b><span>{item.name ?? item.symbol} <span class="m mu">{item.symbol}</span></span></div>{/if}
      {#if item.sector}<div><b>섹터</b><span>{item.sector}</span></div>{/if}
      <div><b>원자료</b><span>{#if item.published_date}<span class="m">{item.published_date}</span>{:else}<span class="mu">{NO_REASON}</span>{/if}</span></div>
      {#if item.tags.length}<div class="wide"><b>태그</b><span>{item.tags.join(' · ')}</span></div>{/if}
      {#if item.blank_reason}<div class="wide"><b>사유</b><span><span class="mu">{item.blank_reason}</span></span></div>{/if}
    </div>
    <h3>내용 <span class="mu">참고 자료</span></h3>
    <p class="pre">{item.content}</p>
    <h3>파일</h3>
    <dl class="fp">
      <dt>원본</dt><dd>{item.source_file ?? NO_REASON}</dd>
      <dt>출처 참조</dt><dd class="m">{item.source}</dd>
      <dt>등록</dt><dd class="m">{item.registered_at ? kstStamp(item.registered_at, now.ms) : (item.registered_at_blank_reason ?? '시각 없음')}</dd>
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
  h3 .mu {
    font-weight: 400;
    font-size: 12px;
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
  .fp dt {
    color: var(--ink3);
    white-space: nowrap;
  }
  .fp dd {
    margin: 0;
    min-width: 0;
    overflow-wrap: anywhere;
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
</style>
