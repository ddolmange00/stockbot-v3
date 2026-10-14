<script lang="ts">
  /**
   * 연구 · 측정(근거 절 맨 끝, 접힘 — 2026-10-14 개편 D4 가) — 매매 판단(진입·순위·사이징)에 쓰지 않는 관측 장부를 한곳에 접어 둔다:
   * 관측 태그·측정 결과 · 선정 품질 축 · 지평 점수 상세(스윙·중장기 — 단타는 폐기된 전략이라 빼다, 2026-09-14) · 슬리브 신호·반대 근거 ·
   * 경제 관측 → 기업 연결(사업 구성 비교 · 원 후보의 관찰 조건 포함) · 보존된 연구 원문. 지우지 않고 옮겼을 뿐이다(명세 문제 5·6).
   * 접힌 머리에 한 줄 요약(몇 가지가 있는지). 값은 생산자 그대로 — 화면이 점수·판정을 만들지 않는다.
   */
  import type { ConsensusBody, FinancialsBody, OverviewBody } from '../../../data/instrument';
  import { kstStamp } from '../../../format';
  import { say } from '../../../glossary';
  import { now } from '../../../now.svelte';
  import Term from '../../../widgets/Term.svelte';
  import ObserveMark from '../../../widgets/state/ObserveMark.svelte';
  import { commonObserve } from '../../../widgets/state/observe';
  import CompanyMacroReview from '../CompanyMacroReview.svelte';
  import ObservedTags from '../ObservedTags.svelte';
  import ResearchHistory from '../ResearchHistory.svelte';
  import SelectionQuality from '../SelectionQuality.svelte';
  import { numberText } from '../view';

  let {
    market,
    symbol,
    overview,
    financials = null,
    consensus = null,
  }: {
    market: 'KR' | 'US';
    symbol: string;
    overview: OverviewBody | null;
    financials?: FinancialsBody | null;
    consensus?: ConsensusBody | null;
  } = $props();

  const hs = $derived(overview?.horizon_scores ?? null);
  /** 단타(INTRADAY) 지평은 폐기된 전략의 점수 — 그리지 않는다(2026-09-14 결정, 명세 문제 6). */
  const scores = $derived((hs?.scores ?? []).filter((h) => h.horizon !== 'INTRADAY'));
  const sleeves = $derived(overview?.sleeves ?? null);
  const parts = $derived(
    [
      overview?.observed_tags ? '관측 태그' : null,
      financials?.selection_quality ? '선정 품질 축' : null,
      scores.length ? '지평 점수' : null,
      sleeves?.length ? '슬리브 신호' : null,
      consensus?.macro_review ? '경제 관측' : null,
      '보존된 연구 원문',
    ].filter((x): x is string => x !== null),
  );
</script>

<details class="fold">
  <summary>연구 · 측정 <span class="dim">— 매매 판단에 쓰지 않는 관측 · {parts.join(' · ')}</span></summary>
  <div class="in">
    {#if overview}<ObservedTags block={overview.observed_tags} />{/if}
    {#if financials?.selection_quality}<SelectionQuality block={financials.selection_quality} />{/if}

    {#if hs && scores.length}
      <h4>지평 점수 <ObserveMark code={hs.authority} /> <span class="dim">— 지평끼리 합산하지 않음{#if hs.analysis_basis} · {say('outlookBasis', hs.analysis_basis)}{/if}{#if hs.pit_cutoff} · 분석 기준 {kstStamp(hs.pit_cutoff, now.minute)}{/if}</span></h4>
      {#if hs.filing_risk_status === 'UNKNOWN'}<p class="line">공시 위험 판단 미확인 — 중요도만으로 위험을 확정하지 않음</p>{/if}
      {#if hs.daily_basis}
        {#if hs.analysis_reprocessing}
          <p class="line">과거 입력 보정 판본 · 당시 판단과 구분 · 재처리 {hs.analysis_reprocessing.reprocessed_at}</p>
        {/if}
        <p class="line">분석 일봉 — {typeof hs.daily_basis.completed_through === 'string' ? `${hs.daily_basis.completed_through} 완료분까지` : '완료 기준 미확인'}{typeof hs.daily_basis.included_count === 'number' ? ` · ${hs.daily_basis.included_count}봉` : ''}{typeof hs.daily_basis.blank_reason === 'string' ? ` · ${hs.daily_basis.blank_reason}` : ''}</p>
        <p class="line">가격 관측 — {hs.price_receipt?.as_of ? kstStamp(hs.price_receipt.as_of, now.minute) : '관측 시각 없음'} · 가격과 완료 일봉의 기준을 각각 표시</p>
      {:else if Object.hasOwn(hs, 'daily_basis')}
        <p class="line">완료 일봉 기준 영수증 없음 — 원래 분석의 봉 기준 미확인</p>
      {/if}
      <dl class="read">
        {#each scores as h (h.horizon)}
          <div>
            <dt><Term domain="scoreHorizon" code={h.horizon} /></dt>
            <dd class="tnum">
              {#if h.score.score !== null}<b>{numberText(h.score.score)}</b>{#if h.score.grade} · {h.score.grade}{/if} ·{/if}
              <Term domain="horizonStatus" code={h.score.status} />
              {#if h.score.coverage !== null}<span class="dim"> · 근거 {Math.round(h.score.coverage * 100)}%</span>{/if}
            </dd>
          </div>
          {#if h.score.missing_evidence.length}
            <p class="line">빠진 근거 — {#each h.score.missing_evidence as m, i (m)}{i ? ' · ' : ''}<Term domain="researchCode" code={m} />{/each}</p>
          {/if}
        {/each}
      </dl>
    {/if}

    {#if sleeves?.length}
      <h4>슬리브 신호 · 반대 근거 <ObserveMark code={commonObserve(sleeves.map((s) => s.authority))} /></h4>
      {#each sleeves as s, i (s.sleeve ?? i)}
        <div class="sleeve">
          <p><b><Term domain="researchSleeve" code={s.sleeve} /></b> · <Term domain="sleeveStatus" code={s.status} /></p>
          {#if s.observed_signals.length}<p class="line">신호 — {#each s.observed_signals as c, j (c)}{j ? ' · ' : ''}<Term domain="researchCode" code={c} />{/each}</p>{/if}
          {#if s.counter_evidence.length}<p class="line">반대 근거 — {#each s.counter_evidence as c, j (c)}{j ? ' · ' : ''}<Term domain="researchCode" code={c} />{/each}</p>{/if}
        </div>
      {/each}
    {/if}

    {#if consensus}<CompanyMacroReview value={consensus.macro_review} id="research-macro" />{/if}
    {#key `${market}:${symbol}`}<ResearchHistory {market} {symbol} />{/key}
  </div>
</details>

<style>
  .fold {
    border-top: 1px solid var(--line);
    padding-top: 8px;
  }

  .fold > summary {
    cursor: pointer;
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .in {
    display: grid;
    gap: var(--sp-16);
    padding-top: 12px;
    min-width: 0;
  }

  h4 {
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink2);
  }

  .dim,
  .line {
    font-size: var(--fs-12);
    font-weight: 400;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .read {
    display: grid;
    gap: 2px;
    max-width: 640px;
  }

  .read div {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    min-height: var(--kv-row-h);
    align-items: baseline;
    border-bottom: 1px solid var(--line);
  }

  dt {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  dd {
    font-size: var(--fs-14);
    color: var(--ink);
    text-align: right;
  }

  .sleeve {
    padding: 6px 0;
    border-bottom: 1px solid var(--line);
  }

  .sleeve p {
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }
</style>
