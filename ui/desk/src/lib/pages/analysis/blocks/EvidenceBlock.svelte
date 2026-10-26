<script lang="ts">
  /**
   * 근거(근거 절 · 2026-10-14 개편 — 옛 근거·품질 탭) — 분석 정본의 근거 구획(원천 · 건강 · 커버리지 · 기준 시각 · 사유) · 빠진 능력 · 기준 시각.
   * 건강·사유는 생산자 판정 그대로(화면이 등급을 만들지 않는다). 파생 지표·지배구조 안쪽의 빈 칸 사유도 원문으로.
   * 분석 id · 리비전 · 증거 세트 id · 스키마 같은 식별자는 본문이 아니라 출처 표지에, 원천 id 는 이름 사전으로(원 id 는 툴팁 — 명세 문제 10).
   * 폰(≤ 760px, 2026-10-26 — 여섯 칸 표가 두세 글자씩 세로로 접히던 것): 구획마다 한 행(구획 이름 | 건강, 회색 줄 = 커버리지 · 원천 또는
   * 사유), 누르면 시트에 그 행의 칸 전부(건강 · 커버리지 · 기준 시각 · 원천 · 사유). 사유의 개발 글자는 화면 말로(원문은 툴팁).
   */
  import type { AnalysisMeta, EvidenceBody } from '../../../data/instrument';
  import { kstStamp } from '../../../format';
  import { say } from '../../../glossary';
  import { now } from '../../../now.svelte';
  import Sheet from '../../../shell/Sheet.svelte';
  import Term from '../../../widgets/Term.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import FactList, { type Fact } from '../../../widgets/FactList.svelte';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
  import SourceNote from '../SourceNote.svelte';
  import { plainWords } from '../plainWords';
  import { sourceText } from '../../../reasons.svelte';
  import ValueView from '../../brief/ValueView.svelte';
  import { EVIDENCE_SECTION_LABEL, field, missingCapabilities } from '../view';

  let { body, meta }: { body: EvidenceBody; meta: AnalysisMeta | null } = $props();

  function text(v: unknown): string {
    return v === null || v === undefined ? '—' : typeof v === 'number' ? (v <= 1 && v >= 0 ? `${Math.round(v * 1000) / 10}%` : String(v)) : String(v);
  }

  const phone = $derived(viewport.narrow);
  type Sec = Record<string, unknown>;
  const str = (v: unknown): string | null => (typeof v === 'string' && v !== '' ? v : null);
  const nameOf = (s: Sec): string => {
    const name = String(field(s, 'section') ?? field(s, 'source') ?? '—');
    return EVIDENCE_SECTION_LABEL[name] ?? name;
  };
  /** 폰 행의 회색 줄 — 사유가 있으면 사유(화면 말), 없으면 커버리지 · 원천. */
  function secLine(s: Sec): string {
    const why = str(field(s, 'blank_reason'));
    if (why) return plainWords(why).text;
    const cov = field(s, 'coverage');
    return [cov === null || cov === undefined ? null : `커버리지 ${text(cov)}`, sourceText(str(field(s, 'source')))].filter(Boolean).join(' · ');
  }
  function secFacts(s: Sec): Fact[] {
    const health = str(field(s, 'health'));
    const asOf = str(field(s, 'as_of'));
    const why = plainWords(str(field(s, 'blank_reason')));
    return [
      { label: '건강', value: health ? say('status', health, health) : null, why: '건강 판정 없음' },
      { label: '커버리지', value: field(s, 'coverage') === null || field(s, 'coverage') === undefined ? null : text(field(s, 'coverage')), why: '커버리지 값 없음' },
      { label: '기준 시각', value: asOf ? kstStamp(asOf, now.minute) : null, why: '기준 시각 없음' },
      // 사유 줄은 서버가 사유를 실었을 때만(정상 구획에 "사유 없음" 칸을 만들지 않는다).
      ...(why.text ? [{ label: '사유', value: why.text, hint: why.raw }] : []),
    ];
  }
  let picked = $state.raw<Sec | null>(null);
  let sheetOpen = $state(false);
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
    {#if phone}
      <div class="plist">
        {#each body.sections as s, i (i)}
          {@const health = str(field(s, 'health'))}
          <PhoneRow
            title={nameOf(s)}
            line={secLine(s)}
            value={health ? say('status', health, health) : '—'}
            note={str(field(s, 'as_of')) ? kstStamp(str(field(s, 'as_of')) as string, now.minute) : null}
            label="{nameOf(s)} 근거 자세히"
            onopen={() => {
              picked = s;
              sheetOpen = true;
            }}
          />
        {/each}
      </div>
    {:else}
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
    {/if}
  </div>

  <div class="part">
    <h3>빠진 능력 · 칸별 빈 사유</h3>
    <p class="caps">
      {#each missingCapabilities(body.missing_capabilities) as cap (cap.code)}<span class="chip" use:tip={cap.detail}>{cap.label}</span>{:else}<span class="why">빠진 능력 없음</span>{/each}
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

{#if picked}
  {@const s = picked}
  {@const src = str(field(s, 'source'))}
  <Sheet open={sheetOpen} onclose={() => (sheetOpen = false)} label="{nameOf(s)} 근거">
    {#snippet head()}<h3 class="sh">{nameOf(s)}</h3>{/snippet}
    <div class="sb">
      <FactList facts={secFacts(s)} label="{nameOf(s)} 근거 칸" />
      <!-- 원천은 여러 개를 잇는 긴 글이라 이름–값 줄 대신 아래 한 문단(이름 칸이 세로로 접히지 않게). -->
      <p class="srcl" use:tip={src ? `원천 id ${src}` : null}><span class="k">원천</span>{src ? sourceText(src) : '원천 표기 없음'}</p>
    </div>
  </Sheet>
{/if}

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

  .plist {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    border-top: 1px solid var(--line);
  }

  h3.sh {
    margin: 0;
    padding: 0 4px 4px;
    font-size: 18px;
    font-weight: 700;
    color: var(--ink);
  }

  .sb {
    padding: 0 16px 24px;
  }

  .srcl {
    display: grid;
    gap: 4px;
    margin: 0;
    padding: 12px 0;
    font-size: 15px;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .srcl .k {
    font-size: 14px;
    color: var(--ink2);
  }

  @media (max-width: 760px) {
    h3,
    .cnt,
    .pit .k,
    h4,
    .chip {
      font-size: 14px;
    }

    .chip {
      padding: 4px 10px;
    }
  }
</style>
