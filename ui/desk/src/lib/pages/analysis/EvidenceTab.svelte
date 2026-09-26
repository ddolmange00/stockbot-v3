<script lang="ts">
  /**
   * 근거·품질 탭(§5.4) — 분석 정본의 근거 구획(원천 · 건강 · 커버리지 · as-of · 사유) · 빠진 능력 · PIT 기준시각 · 리비전 · 증거 세트 id.
   * 건강·사유는 생산자 판정 그대로(화면이 등급을 만들지 않는다). 파생 지표·지배구조 안쪽의 빈 칸 사유도 원문으로.
   */
  import type { AnalysisMeta, EvidenceBody } from '../../data/instrument';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import Term from '../../widgets/Term.svelte';
  import Section from '../auto/Section.svelte';
  import ValueView from '../brief/ValueView.svelte';
  import { EVIDENCE_SECTION_LABEL, field } from './view';

  let { body, meta }: { body: EvidenceBody; meta: AnalysisMeta | null } = $props();

  function text(v: unknown): string {
    return v === null || v === undefined ? '—' : typeof v === 'number' ? (v <= 1 && v >= 0 ? `${Math.round(v * 1000) / 10}%` : String(v)) : String(v);
  }
</script>

<div class="stack">
  <Section id="ev-meta" eyebrow="Q1" title="정본 신원">
    <dl class="read">
      <div><dt>PIT 기준시각</dt><dd class="tnum">{body.pit_cutoff ? kstStamp(body.pit_cutoff, now.minute) : '—'}</dd></div>
      <div><dt>분석 id</dt><dd class="mono">{meta?.analysis_id ?? '—'}</dd></div>
      <div><dt>리비전</dt><dd class="mono">{meta?.revision ?? '—'}</dd></div>
      <div><dt>증거 세트 id</dt><dd class="mono">{meta?.evidence_set_id ?? '—'}</dd></div>
      <div><dt>스키마</dt><dd class="mono">{meta?.schema_version ?? '—'}</dd></div>
    </dl>
  </Section>

  <Section id="ev-sections" eyebrow="Q2" title="근거 구획 건강" meta={{ tone: 'muted', text: `${body.sections.length}구획 · 빠진 능력 ${body.missing_capabilities.length}` }}>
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
              <td class="mono src">{text(field(s, 'source'))}</td>
              <td class="why">{text(field(s, 'blank_reason'))}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  </Section>

  <Section id="ev-missing" eyebrow="Q3" title="빠진 능력 · 칸별 빈 사유">
    <p class="caps">
      {#each body.missing_capabilities as c (c)}<span class="chip">{EVIDENCE_SECTION_LABEL[c] ?? c}</span>{:else}<span class="why">빠진 능력 없음</span>{/each}
    </p>
    {#if body.detail_blank_reasons.derived_metrics}
      <h3>파생 지표</h3>
      <ValueView value={body.detail_blank_reasons.derived_metrics} />
    {/if}
    {#if body.detail_blank_reasons.governance}
      <h3>지배구조·자본거래</h3>
      <ValueView value={body.detail_blank_reasons.governance} />
    {/if}
  </Section>
</div>

<style>
  .stack {
    display: grid;
    gap: var(--sp-24);
  }

  .read {
    display: grid;
    gap: 4px;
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
    font-size: var(--fs-13);
    color: var(--ink);
    text-align: right;
    overflow-wrap: anywhere;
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
