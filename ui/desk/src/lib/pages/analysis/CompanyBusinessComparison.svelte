<script lang="ts">
  import { BUSINESS_COMPARISON_AUTHORITY, type CompanyBusinessComparison } from '../../data/companyBusinessComparison';
  import ObserveMark from '../../widgets/state/ObserveMark.svelte';
  import { kstShort } from './view';
  let { value }: { value: CompanyBusinessComparison | null } = $props();
  const labels: Record<string, string> = {
    BUSINESS_DIMENSION_SOURCE_MISSING: '사업 차원 원 입력 없음', BUSINESS_SOURCE_CLOCK_UNKNOWN_OR_FUTURE: '원 입력 시각 미확인 또는 기준 이후',
    BUSINESS_COMPONENT_NOT_LIVE: '사업 자료 정상 수집 상태 미충족', NO_COMPARABLE_RETAINED_BUSINESS_DOMAIN: '비교 가능한 보존 사업 자료 없음',
    XBRL_EVIDENCE_MISSING: 'XBRL 근거 미보존', QNAME_SOURCE_DECLARATIONS_NOT_CAPTURED: '원문 이름공간 선언 미보존',
    FILING_CLOCK_AFTER_COMPANY_CUTOFF: '분석 기준 이후 접수', SOURCE_ENTITY_OR_ARCHIVE_URL_MISMATCH: '공시 기업·원문 경로 불일치',
    AMBIGUOUS_DIMENSION_AXES: '사업 차원 축 중복', EXACT_PRIOR_INTERVAL_MISSING: '같은 전년 보고기간 없음',
    RETAINED_INTERVAL_HAS_UNUSABLE_OBSERVATION: '해당 기간에 사용할 수 없는 관측 포함', CONFLICTING_REPORTS_REQUIRE_REVISION_POLICY: '같은 기간 값 충돌 · 정정 정책 필요',
    NONFINITE_DIFFERENCE: '변화량 유한 계산 불가', NONPOSITIVE_PRIOR_DENOMINATOR: '전년 값 0 이하 · 증가율 미정의', NONFINITE_PERCENT_CHANGE: '증가율 유한 계산 불가',
  };
  const label = (s: string) => labels[s] ?? s;
  const quantity = (n: number | null) => n === null ? '미확인' : String(n);
  const interval = (p: (string | null)[]) => p[0] === null ? `${p[1]} 시점` : `${p[0]} ~ ${p[1]}`;
</script>

<div class="business">
  <h3>공시 사업 구성 · 동일 기간 비교 <ObserveMark code={value ? BUSINESS_COMPARISON_AUTHORITY : null} /></h3>
  {#if !value}
    <p class="basis">이 원 연구 판본에는 검증한 사업 비교가 제공되지 않았습니다.</p>
  {:else}
    <p class="basis">당시 분석 기준 {kstShort(value.cutoff)}</p>
    <p>보존된 동일 기업·사업 차원·단위·기간의 값만 비교했습니다. 전체 기업의 최신 노출이나 실제 매매 후보를 뜻하지 않습니다.</p>
    {#if value.reason}<p>{label(value.reason)}</p>{/if}
    {#if value.coverage}
      <p>보존 원 기록 {value.coverage.source}건 · 제외 {value.coverage.excluded}건 · 비교 영역 {value.coverage.domains}개 · 값 비교 가능 {value.coverage.comparable}개</p>
      <p class="basis">원 수집자의 문서 처리 커버리지 {value.coverage.processing === null ? '미확인' : String(value.coverage.processing)} · 기업 노출 커버리지와 다른 분모입니다.</p>
    {/if}
    {#each value.rows as row (row.id)}
      <article>
        <h4>{row.concept}</h4>
        <p class="basis">CIK {row.entity} · {row.periodKind === 'INSTANT' ? '시점 값' : '기간 값'} · 원 단위 {row.units.join(', ') || '미확인'}</p>
        <dl>{#each row.dimensions as d, i (i)}<div><dt>{d.axis}</dt><dd>{d.member}</dd></div>{/each}</dl>
        <dl>
          <div><dt>보존된 최근 기간 {interval(row.currentInterval)}</dt><dd>{quantity(row.current)}</dd></div>
          <div><dt>같은 전년 기간 {interval(row.priorInterval)}</dt><dd>{quantity(row.prior)}</dd></div>
          <div><dt>변화량</dt><dd>{quantity(row.change)}</dd></div>
          <div><dt>전년 대비</dt><dd>{row.yoy === null ? '미확인' : `${String(row.yoy)}%`}{row.yoyReason ? ` · ${label(row.yoyReason)}` : ''}</dd></div>
        </dl>
        {#if row.reason}<p>{label(row.reason)}</p>{/if}
        <details><summary>두 기간의 원문 · 당시 접수 근거</summary>
          {#each [{ title: '최근 기간', rows: row.currentRecords }, { title: '전년 기간', rows: row.priorRecords }] as group (group.title)}
            <h5>{group.title}</h5>
            {#each group.rows as source (source.id)}
              <p><a href={source.url} target="_blank" rel="noopener noreferrer">{source.title}</a></p>
              <p class="basis">접수 {kstShort(source.acceptedAt)} · 원 시각 {source.acceptedRaw}<br />문맥 {source.context} · 위치 {source.locator}<br />원 문서 지문 {source.documentHash}<br />보존 기록 지문 {source.hash}</p>
            {/each}
          {/each}
          <p class="basis">접수 메타데이터와 보존 입력·계산을 대조했습니다. 원문 HTML 전체 재해석이나 과거 시스템 가용성을 입증하지 않습니다.</p>
        </details>
      </article>
    {/each}
    <details><summary>원 입력 판본 · 제외 기록 · 해석 한계</summary>
      <p class="basis">원 분석 {value.sourceId}<br />사업 원 입력 지문 {value.sourceHash}</p>
      {#each value.dispositions.filter(r => r.status === 'EXCLUDED') as r (r.id)}<p>{r.id} · {r.reason ? label(r.reason) : '제외 사유 미확인'}<br /><span class="basis">{r.hash}</span></p>{/each}
      <ul>{#each value.limits as limit, i (i)}<li>{limit}</li>{/each}</ul>
    </details>
  {/if}
</div>

<style>
  .business { padding: 12px 0; border-bottom: 1px solid var(--line2); }
  p, dl, ul { font-size: var(--fs-12); line-height: 1.8; margin: 8px 0; }
  h3, h4 { font-size: var(--fs-13); margin: 12px 0 6px; overflow-wrap: anywhere; }
  h5, summary { font-size: var(--fs-12); } summary { cursor: pointer; }
  .basis, dt { color: var(--ink3); overflow-wrap: anywhere; }
  dl div { display: flex; flex-wrap: wrap; gap: 6px 16px; margin: 6px 0; }
  dd { margin: 0; overflow-wrap: anywhere; }
  article { padding: 8px 0; border-top: 1px solid var(--line2); }
  a { color: var(--ink2); } ul { padding-left: 18px; }
</style>
