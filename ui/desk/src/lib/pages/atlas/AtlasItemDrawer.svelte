<script lang="ts">
  /**
   * P-13 리포트·지식 드로어 — plan/UI.md §6: 종류 · 종목(신뢰도) · 증권사 · 발간일 · 목표가(결측이면 사유) · 요약 · 원본 경로 ·
   * 등록 시각 · 해시. 값은 열려 있는 §21 주제(`ui.report_library.v1` · `ui.knowledge.v1`)에서 id 로 찾는다(따로 요청하지 않음).
   * 원문 PDF 는 서빙하지 않는다 — 보관 경로만 보인다(열람은 로컬 파일).
   */
  import { demandTopics, desk } from '../../data/client.svelte';
  import { NO_REASON } from '../../blank';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import Drawer from '../../shell/Drawer.svelte';
  import type { OverlayEntry } from '../../shell/overlay.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Term from '../../widgets/Term.svelte';

  let { entry, source, id }: { entry: OverlayEntry; source: 'knowledge' | 'library'; id: string } = $props();

  $effect(() => demandTopics('atlas-p13', [source === 'knowledge' ? 'atlasKnowledge' : 'atlasLibrary']));

  const record = $derived(source === 'library' ? (desk.atlasLibrary.env?.data.items.find((r) => r.file_sha256 === id) ?? null) : null);
  const item = $derived(source === 'knowledge' ? (desk.atlasKnowledge.env?.data.items.find((r) => r.item_id === id) ?? null) : null);
  const loaded = $derived(source === 'library' ? desk.atlasLibrary.env !== null : desk.atlasKnowledge.env !== null);
  const title = $derived(record ? (record.title ?? record.source_file) : item ? item.title : '자료');
</script>

<Drawer {entry} {title}>
  {#snippet subtitle()}{source === 'library' ? '자료실 기록' : '지식 항목'} · <span class="mono">{id.slice(0, 16)}</span>{/snippet}
  {#if !loaded}
    <SkLines lines={5} label="자료" />
  {:else if record}
    <dl>
      <div><dt>종류</dt><dd><Term domain="docKind" code={record.doc_kind} />{#if record.doc_kind_reason}<span class="why"> — {record.doc_kind_reason}</span>{/if}</dd></div>
      <div><dt>종목</dt><dd>{#if record.symbol}{record.name ?? record.symbol} <span class="mono">{record.symbol}</span>{#if record.name_blank_reason}<span class="why"> — {record.name_blank_reason}</span>{/if}{:else}{record.symbol_blank_reason ?? '종목 미매칭'}{/if} · <Term domain="symbolConfidence" code={record.symbol_confidence} /></dd></div>
      {#if record.symbol_candidates.length}<div><dt>종목 후보</dt><dd class="mono">{record.symbol_candidates.join(', ')}</dd></div>{/if}
      <div><dt>증권사</dt><dd>{record.broker ?? record.broker_blank_reason ?? NO_REASON}</dd></div>
      <div><dt>발간일</dt><dd>{record.published_date ?? record.published_date_blank_reason ?? NO_REASON}</dd></div>
      <div><dt>목표가</dt><dd class="tnum">{record.target_price_krw !== null ? `${record.target_price_krw.toLocaleString('ko-KR')}원(그 리포트의 주장)` : (record.target_price_blank_reason ?? NO_REASON)}</dd></div>
      <div><dt>투자의견</dt><dd>{record.opinion ?? record.opinion_blank_reason ?? NO_REASON}</dd></div>
      <div><dt>등록</dt><dd>{record.registered_at ? kstStamp(record.registered_at, now.ms) : (record.registered_at_blank_reason ?? '시각 없음')}</dd></div>
      <div><dt>원본 파일</dt><dd class="wrap">{record.source_file}</dd></div>
      <div><dt>보관 경로</dt><dd class="wrap mono">{record.processed_relpath ?? NO_REASON}</dd></div>
      {#if record.source_url}<div><dt>원문 주소</dt><dd class="wrap"><a href={record.source_url} target="_blank" rel="noopener noreferrer">{record.source_url}</a></dd></div>{/if}
      <div><dt>해시</dt><dd class="wrap mono">{record.file_sha256}</dd></div>
      <div><dt>본문</dt><dd>{record.full_text_chars !== null ? `${record.full_text_chars.toLocaleString('ko-KR')}자 추출(${record.extractor ?? `추출기 — ${NO_REASON}`})` : (record.text_blank_reason ?? NO_REASON)}</dd></div>
    </dl>
    <section class="sum">
      <h3>요약 <span class="ai">로컬 모델 요약{record.summary ? ` · ${record.summary.model}` : ''}</span></h3>
      {#if record.summary}
        {@const s = record.summary}
        <p>{s.thesis}</p>
        {#if s.key_points.length}<p class="k">핵심</p><ul>{#each s.key_points as t, i (i)}<li>{t}</li>{/each}</ul>{/if}
        {#if s.key_metrics.length}<p class="k">수치</p><ul>{#each s.key_metrics as t, i (i)}<li>{t}</li>{/each}</ul>{/if}
        {#if s.risks.length}<p class="k">위험</p><ul>{#each s.risks as t, i (i)}<li>{t}</li>{/each}</ul>{/if}
        <p class="k">목표가 근거 · {s.target_basis ?? NO_REASON}</p>
        {#if s.keywords.length}<p class="k">키워드 · {s.keywords.join(' · ')}</p>{/if}
        {#if s.generated_at}<p class="k">요약 시각 {kstStamp(s.generated_at, now.ms)}</p>{/if}
      {:else}
        <p class="why">{record.summary_blank_reason ?? '요약 없음'}</p>
      {/if}
      {#if record.strategy_proposal_ids.length}<p class="k">전략 제안 · {record.strategy_proposal_ids.join(', ')}</p>{:else if record.strategy_blank_reason}<p class="k">전략 제안 없음 — {record.strategy_blank_reason}</p>{/if}
    </section>
  {:else if item}
    <dl>
      <div><dt>종류</dt><dd><Term domain="knowledgeKind" code={item.kind} /></dd></div>
      {#if item.symbol}<div><dt>종목</dt><dd>{item.name ?? item.symbol} <span class="mono">{item.symbol}</span>{#if item.blank_reason}<span class="why"> — {item.blank_reason}</span>{/if}</dd></div>{/if}
      {#if item.sector}<div><dt>섹터</dt><dd>{item.sector}</dd></div>{/if}
      <div><dt>원자료 발행</dt><dd>{item.published_date ?? NO_REASON}</dd></div>
      <div><dt>등록</dt><dd>{item.registered_at ? kstStamp(item.registered_at, now.ms) : (item.registered_at_blank_reason ?? '시각 없음')}</dd></div>
      <div><dt>원본 파일</dt><dd class="wrap">{item.source_file ?? NO_REASON}</dd></div>
      <div><dt>출처 참조</dt><dd class="wrap mono">{item.source}</dd></div>
      {#if item.tags.length}<div><dt>태그</dt><dd>{item.tags.join(' · ')}</dd></div>{/if}
    </dl>
    <section class="sum">
      <h3>내용 <span class="ai">외부 문서에서 뽑은 요약 · 조언 모델의 참고 자료(판단 규칙 아님)</span></h3>
      <p class="pre">{item.content}</p>
    </section>
  {:else}
    <p class="why">이 {source === 'library' ? '기록' : '항목'}이 지금 목록에 없음 — 갱신으로 빠졌거나 응답 상한 밖일 수 있음</p>
  {/if}
</Drawer>

<style>
  dl {
    display: grid;
    gap: 6px;
    margin: 0 0 16px;
  }

  dl > div {
    display: grid;
    grid-template-columns: 88px minmax(0, 1fr);
    gap: 8px;
  }

  dt {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  dd {
    margin: 0;
    color: var(--ink);
    font-size: var(--fs-14);
    min-width: 0;
  }

  .wrap {
    overflow-wrap: anywhere;
  }

  .mono {
    font-family: var(--f-mono);
    font-size: 0.92em;
  }

  .why {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .sum {
    display: grid;
    gap: 6px;
    border-top: 1px solid var(--line);
    padding-top: 12px;
  }

  h3 {
    font-size: var(--fs-15);
    font-weight: 600;
  }

  .ai {
    font-size: var(--fs-12);
    font-weight: 400;
    color: var(--ink3);
  }

  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  ul {
    margin: 0;
    padding-left: 18px;
    font-size: var(--fs-14);
  }

  .pre {
    white-space: pre-wrap;
  }
</style>
