<script lang="ts">
  /**
   * 미장 사업부 · 지역 · 고객 보고 값(XBRL 차원) — 행마다 접기, 펼치면 보고 기간 · 계정 · 차원 · 원문 표기 · 접수 시각 · 원문 링크.
   * 폰(≤ 760px, 2026-10-26 — `unitRef` · `context` · SHA256 같은 원문 좌표가 본문 줄로 보이던 것): 원문 단위 · 위치 · 지문은 한 줄
   * "원문 단위 · 위치 · 지문"(밑점선)의 툴팁으로, 접기 머리는 누르는 높이 44px. 값 · 기간 · 계정 · 차원은 그대로.
   */
  import type { XbrlDimensionRow } from '../../data/xbrlDimension';
  import { parseXbrlDimensionTable } from '../../data/xbrlDimension';
  import { tip } from '../../shell/tooltip.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import { kstShort, numberText } from './view';
  let { value }: { value: unknown } = $props();
  const table = $derived(parseXbrlDimensionTable(value));
  const phone = $derived(viewport.narrow);
  /** 폰 툴팁 — 데스크 줄의 원문 좌표 그대로. */
  const coords = (p: NonNullable<XbrlDimensionRow['proof']>) =>
    [
      `scale ${p.scale} · sign ${p.sign || '속성 없음'} · 형식 ${p.format ?? '직접 decimal'}`,
      `unitRef ${p.unitRef ?? '미제공'} · 실제 단위 정의 ${p.unitMeasures.join(' · ') || '미확인'}`,
      `context ${p.contextId} · ${p.locator}`,
      `원문 SHA256 ${p.documentHash}`,
    ].join(' / ');
</script>

{#if table.rows.length || table.defects.length}
  <div class="dimensions">
    <p class="limit">사업부·지역·고객의 보고 값입니다. 지역 매출을 통화 노출·최종 수요·기업 순효과로 단정하지 않습니다.</p>
    {#if table.defects.length}
      <details><summary>형식 결함 {table.defects.length}건 · 숫자 비교 제외</summary>
        {#each table.defects as defect, i (i)}<p>{defect.id ?? `행 ${defect.index + 1}`} · {defect.reason}</p>{/each}
      </details>
    {/if}
    {#each table.rows as row (row.id)}
      <details>
        <summary>{row.title} · {row.period}{#if row.proof?.status === 'OBSERVED'} · {numberText(row.proof.value)} {row.proof.unit}{:else} · 비교 근거 미확인{/if}</summary>
        {#if row.proof}
          {@const proof = row.proof}
          {#if proof.reason}<p>숫자 비교 제외 · {proof.reason}</p>{/if}
          <p>보고 기간 {proof.periodStart ? `${proof.periodStart} ~ ${proof.periodEnd}` : `${proof.periodEnd} 시점`} · {proof.periodKind === 'DURATION' ? '기간 값 — 분기·누적·연간은 시작일과 함께 확인' : '시점 값'}</p>
          <p>계정 {proof.concept}</p>
          <ul>{#each proof.dimensions as pair, i (i)}<li>{pair.axis} → {pair.member}</li>{/each}</ul>
          {#if phone}
            <p>원문 표기 {proof.rawText}</p>
            <p>SEC 접수 {kstShort(proof.acceptedAt)} · 문서 수신 시각 미제공 — 접수 시각만으로 과거 수신을 확정하지 않습니다.</p>
            <p class="hash"><span class="coord" use:tip={coords(proof)}>원문 단위 · 위치 · 지문</span></p>
          {:else}
          <p>원문 표기 {proof.rawText} · scale {proof.scale} · sign {proof.sign || '속성 없음'} · 형식 {proof.format ?? '직접 decimal'}</p>
          <p>unitRef {proof.unitRef ?? '미제공'} · 실제 단위 정의 {proof.unitMeasures.join(' · ') || '미확인'}</p>
          <p>SEC 접수 {kstShort(proof.acceptedAt)} · 문서 수신 시각 미제공 — 접수 시각만으로 과거 수신을 확정하지 않습니다.</p>
          <p>context {proof.contextId} · {proof.locator}</p>
          <p class="hash">원문 SHA256 {proof.documentHash}</p>
          {/if}
        {:else}<p>구 판본의 원문·단위·변환 근거가 없어 숫자 비교를 보류합니다.</p>{/if}
        <a href={row.sourceUrl} target="_blank" rel="noopener noreferrer">공시 원문 ↗</a>
      </details>
    {/each}
  </div>
{/if}

<style>
  .dimensions { margin-top: 12px; font-size: 12px; line-height: 1.65; }
  .limit, .hash { color: var(--ink3); }
  details { padding: 8px 0; border-bottom: 1px solid var(--line2); }
  summary { cursor: pointer; overflow-wrap: anywhere; }
  p { margin: 6px 0; overflow-wrap: anywhere; }
  ul { padding-left: 18px; overflow-wrap: anywhere; }
  a { color: var(--ink2); }
  .coord { text-decoration: underline dotted; text-underline-offset: 3px; }

  @media (max-width: 760px) {
    .dimensions { font-size: 14px; line-height: 1.55; }
    .limit { font-size: 13px; }
    summary { padding: 10px 0; font-size: 15px; }
    details { padding: 0; }
    .coord { display: inline-flex; align-items: center; min-height: 44px; }
    a { display: inline-flex; align-items: center; min-height: 44px; }
  }
</style>
