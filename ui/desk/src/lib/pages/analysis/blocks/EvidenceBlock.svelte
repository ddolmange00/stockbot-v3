<script lang="ts">
  /**
   * 근거(근거 절 · 2026-10-14 개편 — 옛 근거·품질 탭) — 분석 정본의 근거 구획(원천 · 건강 · 커버리지 · 기준 시각 · 사유) · 빠진 능력 · 기준 시각.
   * 건강·사유는 생산자 판정 그대로(화면이 등급을 만들지 않는다). 파생 지표·지배구조 안쪽의 빈 칸 사유도 원문으로.
   * 분석 id · 리비전 · 증거 세트 id · 스키마 같은 식별자는 본문이 아니라 출처 표지에, 원천 id 는 이름 사전으로(원 id 는 툴팁 — 명세 문제 10).
   */
  import type { AnalysisMeta, EvidenceBody } from '../../../data/instrument';
  import { kstStamp } from '../../../format';
  import { now } from '../../../now.svelte';
  import Term from '../../../widgets/Term.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import SourceNote from '../SourceNote.svelte';
  import { sourceText } from '../../../reasons.svelte';
  import ValueView from '../../brief/ValueView.svelte';
  import { EVIDENCE_SECTION_LABEL, field, missingCapability } from '../view';

  let { body, meta }: { body: EvidenceBody; meta: AnalysisMeta | null } = $props();

  function text(v: unknown): string {
    return v === null || v === undefined ? '—' : typeof v === 'number' ? (v <= 1 && v >= 0 ? `${Math.round(v * 1000) / 10}%` : String(v)) : String(v);
  }
</script>

<div class="stack">
  <p class="pit">
    <span class="k">분석 기준 시각</span> <b class="tnum">{body.pit_cutoff ? kstStamp(body.pit_cutoff, now.minute) : '—'}</b>
    <SourceNote
      lines={[
        meta?.analysis_id ? `분석 id ${meta.analysis_id}` : null,
        meta?.revision ? `리비전 ${meta.revision}` : null,
        meta?.evidence_set_id ? `증거 세트 ${meta.evidence_set_id}` : null,
        meta?.schema_version ? `스키마 ${meta.schema_version}` : null,
      ]}
    />
  </p>

  <div class="part">
    <h3>근거 구획 건강 <span class="cnt">{body.sections.length}구획 · 빠진 능력 {body.missing_capabilities.length}</span></h3>
    <div class="scroll">
      <table>
        <thead>
          <tr><th scope="col">구획</th><th scope="col">건강</th><th scope="col">커버리지</th><th scope="col">as-of</th><th scope="col">원천</th><th scope="col">사유</th></tr>
        </thead>
        <tbody>
          {#each body.sections as s, i (i)}
            {@const name = String(field(s, 'section') ?? field(s, 'source') ?? '—')}
            <tr>
              <th scope="row">{EVIDENCE_SECTION_LABEL[name] ?? name}</th>
              <td><Term domain="status" code={field(s, 'health') as string | null} /></td>
              <td class="tnum">{text(field(s, 'coverage'))}</td>
              <td class="tnum">{typeof field(s, 'as_of') === 'string' ? kstStamp(field(s, 'as_of') as string, now.minute) : '—'}</td>
              <td class="src" use:tip={typeof field(s, 'source') === 'string' ? `원천 id ${field(s, 'source')}` : null}>{sourceText(typeof field(s, 'source') === 'string' ? (field(s, 'source') as string) : null)}</td>
              <td class="why">{text(field(s, 'blank_reason'))}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  </div>

  <div class="part">
    <h3>빠진 능력 · 칸별 빈 사유</h3>
    <p class="caps">
      {#each body.missing_capabilities as c (c)}{@const cap = missingCapability(c)}<span class="chip" use:tip={cap.detail}>{cap.label}</span>{:else}<span class="why">빠진 능력 없음</span>{/each}
    </p>
    {#if body.detail_blank_reasons.derived_metrics}
      <h4>파생 지표</h4>
      <ValueView value={body.detail_blank_reasons.derived_metrics} />
    {/if}
    {#if body.detail_blank_reasons.governance}
      <h4>지배구조·자본거래</h4>
      <ValueView value={body.detail_blank_reasons.governance} />
    {/if}
  </div>
</div>

<style>
  .stack {
    display: grid;
    gap: var(--sp-24);
  }

  .part {
    display: grid;
    gap: 6px;
    min-width: 0;
  }

  .pit {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 10px;
  }

  .pit .k {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .pit b {
    font-size: var(--fs-14);
    font-weight: 500;
    color: var(--ink);
  }

  .cnt {
    margin-left: 4px;
    font-size: var(--fs-13);
    font-weight: 400;
    color: var(--ink3);
  }

  h4 {
    margin-top: 8px;
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink2);
  }

  .scroll {
    overflow-x: auto;
  }

  table {
    border-collapse: collapse;
    font-size: var(--fs-13);
    min-width: 100%;
  }

  th,
  td {
    padding: 6px 8px;
    border-bottom: 1px solid var(--line);
    text-align: left;
    vertical-align: top;
  }

  thead th {
    color: var(--ink3);
    font-weight: 500;
    white-space: nowrap;
  }

  .src {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .why {
    font-size: var(--fs-12);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .caps {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .chip {
    padding: 1px 6px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  h3 {
    margin-top: 12px;
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink3);
  }
</style>
