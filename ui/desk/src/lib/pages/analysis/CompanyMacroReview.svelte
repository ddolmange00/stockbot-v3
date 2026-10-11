<script lang="ts">
  import { MACRO_REVIEW_AUTHORITY, type CompanyMacroReview } from '../../data/companyMacroReview';
  import { say } from '../../glossary';
  import EconomicReading from '../brief/EconomicReading.svelte';
  import CompanyBusinessComparison from './CompanyBusinessComparison.svelte';
  import CompanyCandidateReview from './CompanyCandidateReview.svelte';
  import Section from '../auto/Section.svelte';
  import { kstShort } from './view';

  let { value, id = 'company-macro' }: { value: CompanyMacroReview | null; id?: string } = $props();
  const review = $derived(value?.review ?? null);
  const labels: Record<string, string> = {
    PARTIAL_SUPPORT: '관측 조건 일부 지지 · 기업 순효과 미확정',
    CONTRADICTED_INPUTS: '관측 입력에 반대 근거 있음',
    INSUFFICIENT_INPUTS: '조건 확인 자료 부족',
    INVALIDATED_OR_UNKNOWN_EXPIRY: '당시 만료 또는 만료 기준 미확인',
    WITHIN_DECLARED_WINDOW: '당시 선언 유효기간 안', EXPIRED: '당시 기준에서 만료',
    NO_DECLARED_EXPIRY: '유효기간 미선언', UNKNOWN_INVALID_EXPIRY: '만료 기준 손상',
    inflation_pace_lower: '물가 상승 압력 둔화', payroll_increased: '고용 증가', payroll_decreased: '고용 감소',
    same_month: '같은 대상 월', yield_direction_proxy_negative: '금리 방향 대리 하락', basis_not_expired: '당시 조건 유효',
    NOT_EVALUATED_EXPOSURES_REQUIRED: '기업별 실제 노출 대조 전 · 순효과 미평가',
    NOT_EVALUATED_STRATEGY_JOIN_REQUIRED: '전략 유니버스·자격 대조 전 · 후보 미평가',
    NOT_EVALUATED_CURRENCY_HEDGE_CUSTOMERS_FINANCING_REQUIRED: '통화·헤지·고객·자금조달 노출 대조 전',
    NOT_EVALUATED_NO_NEW_ELIGIBILITY: '가격·전략 자격 미평가',
    OLDER_FACTOR_SNAPSHOT: '이전 발표 표본', UNSUPPORTED_FACTOR: '지원하지 않는 지표',
    NO_ACTUAL_SNAPSHOT: '실제 발표값 없음', AMBIGUOUS_FACTOR_CLOCK_OR_INPUT: '시각·입력 충돌',
    VERIFIED_RECEIPT: '보존된 측정 영수증 대조', RECORDED_LEGACY: '과거 기록 · 새 측정 근거 미충족',
    KIND_FILTER: '자료 종류 제외', METADATA_FILTER: '종목·섹터 불일치',
    REGISTRATION_CLOCK_UNKNOWN: '등록 시각 미확인', REGISTERED_AFTER_REFERENCE_CLOCK: '참고 조회 뒤 등록',
    PUBLICATION_DATE_UNKNOWN: '발행일 미확인', PUBLICATION_DATE_AFTER_REFERENCE_DAY: '당시 UTC 날짜 비교에서 제외',
    PUBLICATION_DATE_DEFINITELY_AFTER_REFERENCE_CLOCK: '시각 불명 범위를 고려해도 미래 발행일',
    INJECTION_REJECTED: '자료 오염 검사 거절', STRATEGY_NOTE_CAP: '공통 전략 노트 상한',
    TOP_N_LIMIT: '참고 건수 상한', CHAR_BUDGET: '참고 전문 길이 상한',
    RECENCY: '원 발행·등록 순서', RANKED: '기록된 검색 순위', RECENCY_AFTER_ERROR: '검색 오류 · 원 순서 사용',
    NO_VISIBLE_OBSERVATION_NOT_A_PAST_ABSENCE_RECEIPT: '조회 시점 안의 등록 관측 없음 · 과거 부재 증명 아님',
    AMBIGUOUS_LATEST_OBSERVATION_CLOCK: '최근 등록 사건의 시각 순서 미확인',
    LATEST_ATTEMPT_NOT_CONFIRMED_PUBLISHED: '최근 등록 시도의 게시 확인 미완료',
    CURRENT_BYTES_DIFFER_FROM_LATEST_PUBLICATION: '현재 원문과 최근 게시 관측의 원문 지문 불일치',
  };
  const label = (code: string) => labels[code] ?? code;
  const measured = (n: number | null, unit: string | null) => n === null ? '미확인' : `${n > 0 ? '+' : ''}${String(n)}${unit === 'PERCENT' ? '%' : unit ? ` ${unit}` : ' · 단위 미확인'}`;
</script>

<Section {id} title="경제 관측 → 기업 연결" observe={review ? MACRO_REVIEW_AUTHORITY : null}>
  {#if value?.references}
    <details>
      <summary>설명 참고자료 · {value.references.selected}건 선택 / 전체 {value.references.corpus}건</summary>
      <p class="basis">참고 조회 {kstShort(value.references.asOf)} · {label(value.references.rankingStatus)}</p>
      <p class="basis">회사 분석 기준 {kstShort(value.references.companyCutoff)} · {value.references.sourceId}</p>
      <p>당시 연구의 참고 조회 시점에 읽은 자료입니다. 과거 회사 분석 시점의 시스템 가용성은 입증하지 않았습니다. 종목 후보 수와는 다른 분모입니다.</p>
      <p class="basis">발행일에는 시각·시간대 근거가 없습니다. {value.references.datePolicy === 'LEGACY_UTC_REFERENCE_DAY' ? '이 원 연구는 당시 UTC 날짜 비교 규칙을 사용했습니다.' : '경계 날짜를 확정된 미래 시각으로 간주하지 않고 보수적인 날짜 범위로 읽었습니다.'}</p>
      {#if value.references.registration}
        <p class="basis">로컬 등록 연결 조회 {kstShort(value.references.registration.asOf)}</p>
        <p>로컬 게시 관측과 원문 일치 {value.references.registration.matched} / 전체 {value.references.corpus}건 · 미확인 {value.references.registration.unconfirmed}건</p>
        <p>선택한 참고자료의 등록 연결 일치 {value.references.registration.selectedMatched} / {value.references.selected}건 · 미확인 {value.references.registration.selectedUnconfirmed}건</p>
        <p class="basis">로컬 게시자의 관측입니다. 원자료 공개 시각·과거 시스템 가용성·매매 자격을 입증하지 않습니다.</p>
        <dl class="checks">{#each value.references.registration.reasons as row (row.reason)}<div><dt>{label(row.reason)}</dt><dd>{row.count}건</dd></div>{/each}</dl>
      {:else}<p class="basis">이 원 연구에는 등록 사건 연결이 보존돼 있지 않습니다. 정상으로 간주하지 않습니다.</p>{/if}
      {#if value.references.sourceStatus !== 'READABLE_ITEMS'}<p class="missing">보존한 canonical 참고자료가 없습니다. 전체 데이터의 정상 여부를 뜻하지 않습니다.</p>{/if}
      {#if value.references.indexErrorType}<p class="missing">색인 동기화 오류 기록 · {value.references.indexErrorType}</p>{/if}
      {#if value.references.degradedGroups}<p class="missing">일부 검색 근거 미충족 · {value.references.degradedGroups} / {value.references.rankingGroups}묶음</p>{/if}
      <dl class="checks">{#each value.references.excluded as row (row.reason)}
        <div><dt>{label(row.reason)}</dt><dd>{row.count}건</dd></div>
      {/each}</dl>
    </details>
  {/if}
  {#if !value || !review}
    <p class="missing">{value?.blankReason ?? '이 서버 판본은 기업 매크로 연구 입력을 제공하지 않습니다.'}</p>
  {:else}
    <p class="basis">당시 연구 기준 {value.cutoff ? kstShort(value.cutoff) : '미확인'}</p>
    {#if value.matchesCurrent === false}<p class="missing">현재 저장 분석과 다른 판본의 연구입니다. 아래 조건은 당시 입력 기준입니다.</p>
    {:else if value.matchesCurrent === null}<p class="missing">현재 저장 분석과의 일치 여부를 확인하지 못했습니다.</p>{/if}
    <p>{label(review.effectStatus)}</p>
    <p>{label(review.candidateStatus)}</p>
    {#if review.reason}<p class="missing">자료 보류 사유 · {review.reason}</p>{/if}

    {#each review.paths as path (path.key)}
      <article class="path">
        <h3>{path.title}</h3>
        <p class="state">{label(path.status)}</p>
        <dl class="checks">
          {#each path.conditions as condition (condition.key)}
            <div><dt>{label(condition.key)}</dt><dd>{condition.value === null ? '미확인' : condition.value ? '충족' : '미충족'}</dd></div>
          {/each}
        </dl>
        <p><strong>추가 확인 시 검토할 경로</strong> · {path.favorable}</p>
        <p><strong>반대 근거</strong> · {path.opposite}</p>
        <details><summary>기업·가격·전략 연결에 필요한 자료</summary><ul>{#each path.required as row, i (i)}<li>{row}</li>{/each}</ul></details>
      </article>
    {/each}

    {#each review.factors as factor (factor.eventId)}
      <details class="factor">
        <summary>{factor.economic.metricLabel ?? factor.kind} · {factor.economic.observation?.period ?? '기간 미확인'}</summary>
        <p class="basis">발표 {kstShort(factor.releasedAt)} · {label(factor.validity)}{factor.expiresAt ? ` · 원 만료 기준 ${factor.expiresAt}` : ''}</p>
        <EconomicReading value={factor.economicValue} />
        <h4>발표 후 기록된 시장 반응</h4>
        <p>{factor.reactionStatus}{factor.reactionCapturedAt ? ` · 수집 ${kstShort(factor.reactionCapturedAt)}` : ' · 수집시각 미확인'}</p>
        {#each factor.axes as axis (axis.axis)}
          <div class="axis">
            <h5>{say('reactionAxis', axis.axis, axis.axis)}</h5>
            <p class="basis">{axis.basis ?? '측정 근거 미확인'}</p>
            <dl class="checks">{#each axis.windows as window, i (i)}
              <div><dt>+{window.minutes}분</dt><dd>{measured(window.value, axis.unit)} · {label(window.status)}{window.reason ? ` · ${window.reason}` : ''}</dd></div>
            {/each}</dl>
          </div>
        {/each}
        {#if !factor.axes.length}<p class="missing">기록된 반응의 측정 근거가 부족합니다.</p>{/if}
        <p>{factor.counterCase}</p>
        {#if factor.reactionLimit}<p class="basis">{factor.reactionLimit}</p>{/if}
      </details>
    {/each}

    <CompanyBusinessComparison value={value.business} />
    <CompanyCandidateReview value={value.candidate} />
    <details>
      <summary>기업 자료 충족 · 원 입력 · 제외 사유</summary>
      {#if review.company}
        <p>최근 재무 계산 · {say('researchHealth', review.company.financialStatus, review.company.financialStatus)}</p>
        <p>사업 사실 {review.company.businessCount}건 · 차원 사실 {review.company.dimensionCount}건 · 검증된 수량 {review.company.verifiedCount}건</p>
        <p>{label(review.company.effectStatus)} · {label(review.company.strategyStatus)}</p>
      {:else}<p class="missing">기업 자료 충족 대조가 제공되지 않았습니다.</p>{/if}
      {#if review.coverage}
        <p>전체 {review.coverage.input}건 · 채택 {review.coverage.selected}건 · 제외 {review.coverage.excluded}건</p>
        <ul>{#each Object.entries(review.coverage.reasons) as [reason, n] (reason)}<li>{label(reason)} · {n}건</li>{/each}</ul>
        <p>제외 상세 {review.coverage.shown}건 표시 · {review.coverage.omitted}건 생략</p>
      {/if}
      {#each review.exclusions as row, i (i)}<p class="basis">{row.kind ?? '종류 미확인'} · {row.eventId ?? '일정 미확인'} · {label(row.reason)}<br />원 입력 지문 {row.hash}</p>{/each}
      <p class="basis">연구 생성 {value.generatedAt ? kstShort(value.generatedAt) : '미확인'}<br />원 분석 {value.sourceAnalysisId} · 판본 {value.sourceRevision}<br />당시 판단 패킷 {value.packetId}</p>
      <p class="basis">기업 원문 지문 {review.documentHash}<br />매크로 원 입력 지문 {review.inputHash}</p>
      <ul>{#each review.limits as row, i (i)}<li>{row}</li>{/each}</ul>
    </details>
  {/if}
</Section>

<style>
  p { margin: 8px 0; font-size: var(--fs-13); line-height: 1.7; }
  h3, h4 { font-size: var(--fs-13); font-weight: 600; margin: 12px 0 6px; }
  h5 { font-size: var(--fs-12); font-weight: 500; margin: 10px 0 4px; }
  .basis { color: var(--ink3); font-size: var(--fs-12); overflow-wrap: anywhere; }
  .missing, .state { color: var(--ink2); }
  .path, .factor { border-bottom: 1px solid var(--line2); padding: 12px 0; }
  details { padding: 10px 0; }
  summary { cursor: pointer; font-size: var(--fs-13); }
  ul { padding-left: 18px; font-size: var(--fs-12); line-height: 1.8; color: var(--ink2); }
  .checks { margin: 8px 0; font-size: var(--fs-12); }
  .checks div { display: flex; flex-wrap: wrap; gap: 6px 16px; margin: 6px 0; }
  dt { color: var(--ink3); } dd { margin: 0; overflow-wrap: anywhere; }
</style>
