<script lang="ts">
  import { CANDIDATE_REVIEW_AUTHORITY, type CompanyCandidateReview } from '../../data/companyCandidateReview';
  import ObserveMark from '../../widgets/state/ObserveMark.svelte';
  import { say } from '../../glossary';
  import { kstShort } from './view';
  let { value }: { value: CompanyCandidateReview | null | undefined } = $props();
  const reasons: Record<string, string> = {
    CANDIDATE_SOURCE_NOT_CAPTURED: '당시 스캔 자료가 보존되지 않았습니다.',
    CANDIDATE_SOURCE_NOT_CAPTURED_FOR_MARKET: '이 시장의 스캔 자료가 연결되지 않았습니다.',
    ORIGINAL_ANALYSIS_CANDIDATE_PIN_MISSING: '원 분석에 후보 입력 연결이 없습니다.',
    ORIGINAL_CANDIDATE_INPUT_DOCUMENT_NOT_PRESERVED: '원 후보 입력 문서가 보존되지 않았습니다.',
    EXACT_CANDIDATE_NOT_IN_CAPTURED_SNAPSHOT: '원 후보를 이 스캔 자료에서 찾지 못했습니다.',
    EXACT_CANDIDATE_AMBIGUOUS: '같은 후보의 원행이 중복돼 연결을 보류합니다.',
    CANDIDATE_SOURCE_CLOCK_UNKNOWN: '스캔 작성시각을 확인할 수 없습니다.',
    CANDIDATE_SOURCE_AFTER_ANALYSIS_CUTOFF: '원 분석 기준 뒤의 스캔 자료입니다.',
    CANDIDATE_SOURCE_BEFORE_CANDIDATE_CUTOFF: '스캔 작성시각과 후보 기준시점이 맞지 않습니다.',
    CANDIDATE_ORIGINAL_BAR_INPUT_MISMATCH: '원 후보와 봉 판본이 다릅니다.',
    CANDIDATE_ORIGINAL_CUTOFF_MISMATCH: '원 후보와 기준시점이 다릅니다.',
    CANDIDATE_ORIGINAL_PRICE_MISMATCH: '원 후보와 관측 가격이 다릅니다.',
    CANDIDATE_EVIDENCE_NOT_VALID: '후보 근거 입력이 유효하지 않습니다.',
    SCENARIO_MATCH_NOT_VALID: '원 시나리오 자료를 확인할 수 없습니다.',
    SCENARIO_MATCH_CONTRACT_BROKEN: '원 시나리오 자료의 형식이 손상됐습니다.',
    SCENARIO_MATCH_IDENTITY_MISMATCH: '시나리오와 원 후보의 식별자가 다릅니다.',
    NO_SCENARIO_OUTCOMES_IN_CAPTURED_CANDIDATE: '원 후보에 기록된 시나리오가 없습니다.',
    SCENARIO_EXPIRED_AT_ANALYSIS_CUTOFF: '원 분석 기준에서 이미 만료된 조건입니다.',
    SCENARIO_REJECTED_BY_PRODUCER: '시나리오 생산자가 이 가설을 거절했습니다.',
    SCENARIO_CUTOFF_DIFFERS_FROM_CANDIDATE: '시나리오와 원 후보의 기준시점이 다릅니다.',
    SCENARIO_AFTER_ANALYSIS_CUTOFF: '원 분석 기준 뒤에 작성된 시나리오입니다.',
    REPROCESSED_ANALYSIS_RESEARCH_ONLY: '사후 보정 분석으로 당시 후보 조건을 확정하지 않습니다.',
    ANALYSIS_PRICE_MISSING_OR_AFTER_CUTOFF: '당시 가격이 없거나 기준 뒤의 가격입니다.',
    PRICE_DISTANCE_NUMERIC_RANGE: '가격거리의 수치 범위를 벗어났습니다.',
  };
  const reason = (key: string) => reasons[key] ?? '연결 기준을 충족하지 못했습니다. 아래 원 근거에서 사유를 확인할 수 있습니다.';
</script>

<article>
  <h3>원 후보의 관찰 조건 <ObserveMark code={value ? CANDIDATE_REVIEW_AUTHORITY : null} /></h3>
  {#if !value}
    <p>이 연구에는 원 스캔 조건이 보존되지 않았습니다. 전체 유니버스의 후보 없음 판정이 아닙니다.</p>
  {:else}
    <p>{value.name} · {value.symbol} · {value.market}</p>
    <p class="basis">원 분석 기준 {kstShort(value.cutoff)}</p>
    <p>기업별 매크로 적합성과 현재 전략 진입 자격은 아직 평가하지 않았습니다.</p>
    {#if value.reason}<p>{reason(value.reason)}</p>{/if}
    <p class="basis">원 분석 가격 {value.price ?? '미확인'} · {value.priceAsOf ? kstShort(value.priceAsOf) : '가격시각 미확인'}</p>
    {#each value.outcomes as outcome (outcome.id)}
      <section>
        <h4>{say('strategy', outcome.playbook, '원 스캔 시나리오')}</h4>
        <p>{outcome.status === 'HELD' ? '관찰 보류' : '조건이 기록된 관찰 셋업'}{outcome.reason ? ` · ${reason(outcome.reason)}` : ''}</p>
        <p>기록 진입가 {outcome.entry ?? '미확인'} · 손절 조건가 {outcome.stop ?? '미확인'} · 목표 조건가 {outcome.target ?? '미확인'}</p>
        <p>원 분석 가격에서의 거리 {outcome.distance === null ? '계산 보류' : `${outcome.distance.toFixed(2)}%`}</p>
        <p class="basis">가설 기준 {kstShort(outcome.pit)} · 만료 {kstShort(outcome.expires)}</p>
        <p>현재 확인·무효화 조건의 충족 여부는 판정하지 않았습니다.</p>
        <dl>
          <dt>확인 조건</dt><dd>{outcome.confirmation.length ? outcome.confirmation.map(p => say('predicate', p.id, '미지원 조건 · 원 근거 참조')).join(' · ') : '생산자 선언 없음'}</dd>
          <dt>무효화 조건</dt><dd>{outcome.invalidation.length ? outcome.invalidation.map(p => say('predicate', p.id, '미지원 조건 · 원 근거 참조')).join(' · ') : '생산자 선언 없음'}</dd>
          <dt>만료 확인</dt><dd>{say('predicate', outcome.timeout.id, '원 만료 조건')}</dd>
          <dt>자료 확인</dt><dd>{outcome.freshness.map(p => say('predicate', p.id, '원 자료 조건')).join(' · ')}</dd>
        </dl>
        <details><summary>원 조건·근거 식별자</summary><pre>{JSON.stringify({ scenario_id: outcome.id, confirmation: outcome.confirmation,
          invalidation: outcome.invalidation, timeout: outcome.timeout, freshness: outcome.freshness,
          evidence_keys: outcome.evidenceKeys, rejection_reason: outcome.rejection }, null, 2)}</pre></details>
      </section>
    {/each}
    <details><summary>연결 범위와 한계</summary>
      <p>이 종목의 보존 행 {value.supplied}건 · 정확한 후보 연결 {value.exact}건 · 시나리오 {value.shown}건</p>
      <ul>{#each value.limits as limit}<li>{limit}</li>{/each}</ul>
      <p class="basis">후보 {value.candidateId ?? '미연결'} · 스캔 {value.scanRunId ?? '미연결'}<br />원 입력 지문 {value.sourceHash}</p>
      <pre>{JSON.stringify({ reason: value.reason, dispositions: value.dispositions }, null, 2)}</pre>
    </details>
  {/if}
</article>

<style>
  article, section { padding: 12px 0; border-bottom: 1px solid var(--line2); }
  h3, h4 { font-size: var(--fs-13); margin: 8px 0; }
  p, dl, li, summary { font-size: var(--fs-12); line-height: 1.7; }
  .basis { color: var(--ink3); overflow-wrap: anywhere; }
  dd { margin: 0 0 8px; } dt { color: var(--ink3); }
  pre { white-space: pre-wrap; overflow-wrap: anywhere; font-size: var(--fs-11); }
  summary { cursor: pointer; } ul { padding-left: 18px; }
</style>
