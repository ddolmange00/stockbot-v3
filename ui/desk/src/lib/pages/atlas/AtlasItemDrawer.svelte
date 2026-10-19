<script lang="ts">
  /**
   * P-13 리포트·지식 드로어 — plan/UI.md §6 · TERDIEN 시안 OvItem(10-19): 머리(종류 · 제목) → 핵심 사실 격자(종목 · 증권사 · 날짜 · 목표가 · 의견 · 본문)
   * → 요약(핵심 · 수치 · 위험 · 근거) → 파일(원본 · 보관 경로 · 해시 · 등록) → [종목분석]. 값은 열려 있는 §21 주제(`ui.report_library.v1` · `ui.knowledge.v1`)에서
   * id 로 찾는다(따로 요청하지 않음). 원문 PDF 는 서빙하지 않는다 — 보관 경로만 보인다(열람은 로컬 파일).
   */
  import { demandTopics, desk } from '../../data/client.svelte';
  import { NO_REASON } from '../../blank';
  import { kstStamp } from '../../format';
  import { analysisPath } from '../../nav';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import Drawer from '../../shell/Drawer.svelte';
  import { overlays, type OverlayEntry } from '../../shell/overlay.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Term from '../../widgets/Term.svelte';

  let { entry, source, id }: { entry: OverlayEntry; source: 'knowledge' | 'library'; id: string } = $props();

  $effect(() => demandTopics('atlas-p13', [source === 'knowledge' ? 'atlasKnowledge' : 'atlasLibrary']));

  const record = $derived(source === 'library' ? (desk.atlasLibrary.env?.data.items.find((r) => r.file_sha256 === id) ?? null) : null);
  const item = $derived(source === 'knowledge' ? (desk.atlasKnowledge.env?.data.items.find((r) => r.item_id === id) ?? null) : null);
  const loaded = $derived(source === 'library' ? desk.atlasLibrary.env !== null : desk.atlasKnowledge.env !== null);
  const title = $derived(record ? (record.title ?? record.source_file) : item ? item.title : '자료');
  /** 종목분석으로 — 국장 리포트는 KR(자료실 행에 시장 칸이 없음), 지식 항목은 서버 market. */
  const target = $derived(record?.symbol ? { market: 'KR', code: record.symbol } : item?.symbol ? { market: item.market ?? 'KR', code: item.symbol } : null);
  function openAnalysis() {
    if (!target) return;
    overlays.close(entry.id, false);
    router.navigate(analysisPath(target.market, target.code));
  }
</script>

<Drawer {entry} {title}>
  {#snippet subtitle()}<span class="kd">{source === 'library' ? '리포트' : '지식'}</span> <span class="m mu">{id.slice(0, 16)}</span>{/snippet}
  {#if !loaded}
    <SkLines lines={5} label="자료" />
  {:else if record}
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
  {:else}
    <p class="mu">이 {source === 'library' ? '기록' : '항목'}이 지금 목록에 없음 — 갱신으로 빠졌거나 응답 상한 밖</p>
  {/if}
  {#snippet footer()}
    {#if target}<button type="button" class="btn pri" onclick={openAnalysis}>종목분석</button>{/if}
  {/snippet}
</Drawer>

<style>
  .kd {
    padding: 1px 7px;
    border-radius: 999px;
    background: var(--s3);
    font-size: 12px;
    color: var(--ink2);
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
  .btn {
    height: 32px;
    padding: 0 14px;
    border: 1px solid var(--line2);
    border-radius: 6px;
    background: none;
    font: inherit;
    color: var(--ink);
    cursor: pointer;
  }
  .btn.pri {
    border-color: var(--ink);
    background: var(--ink);
    color: var(--bg);
  }
  .btn:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }
</style>
