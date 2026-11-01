<script lang="ts">
  /**
   * 한 절의 "리포트 줄"(결정 D1 가 — 종목분석 한 문서, 절마다 라이브 값 아래 리포트) — `ui.company_report.v1` 의 그 절만 그린다.
   *
   * (a) 문장 순서대로: VIEW 는 머리 'LLM 의견 · 매매 판단 아님' 한 번 + 기간(단기·중기·장기)·관점, POINT 는 번호 목록, 그 밖은 문단.
   *     확인 불가 문장은 '확인 불가 — …'(필요한 자료는 툴팁). 문장마다 근거 칩. 검사 실패(PASS 아님) 문장은 숨기지 않고 앞에
   *     '검증 실패 — {코드 말}'(세부는 툴팁).
   * (b) 이 절의 표 중 라이브 구획이 이미 그리는 것(`liveTables`)을 뺀 나머지와 빈 것의 원인 줄 — `tableParts`·SectionTables(절 값과
   *     같은 규칙). 절 값(G15 '지금 값', SectionValues)이 표를 그리는 절은 `tables={false}` — 리포트 줄은 문장만(같은 표를 두 번 그리지
   *     않는다: 표는 요청 시각의 값, 문장은 리포트 작성 시각의 값).
   * 절이 리포트에 없으면 아무것도 그리지 않는다. 오늘(KST) 작성이 아니면 맨 앞에 'MM.DD HH:mm 작성'.
   * `part` = 'lead'(의견·핵심 포인트만) · 'rest'(그 밖 문장·표·원인) · 'all' — 표지(ReportCover)가 사이에 적정가 표를 끼운다.
   */
  import {
    checkFailed,
    sectionOf,
    sentenceGroups,
    stanceSplit,
    type CompanyReport,
    type ReportSentence,
  } from '../../../data/companyReport';
  import { kstDay, kstHm } from '../../../format';
  import { reportSay, reportTip } from '../../../glossary-report';
  import { now } from '../../../now.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import EvidenceChip from './EvidenceChip.svelte';
  import SectionTables from './SectionTables.svelte';
  import { NO_PARTS, partsEmpty, tableParts } from './sectionTables';

  let {
    report,
    sectionId,
    market,
    liveTables = [],
    part = 'all',
    stamp = true,
    tables = true,
  }: {
    report: CompanyReport;
    sectionId: string;
    market: 'KR' | 'US';
    /** 라이브 구획이 이미 그리는 표 id — 여기서는 그리지 않는다. */
    liveTables?: readonly string[];
    part?: 'all' | 'lead' | 'rest';
    /** 오늘이 아닌 작성 시각 머리를 이 줄에서 보일지(표지는 상태 줄이 이미 말한다). */
    stamp?: boolean;
    /** 표 · 원인 줄을 그릴지 — 절 값(G15)이 표를 그리는 절은 false(문장만). */
    tables?: boolean;
  } = $props();

  const sec = $derived(sectionOf(report, sectionId));
  const groups = $derived(sec ? sentenceGroups(sec) : null);
  const lead = $derived(part !== 'rest');
  const rest = $derived(part !== 'lead');

  /** 오늘(KST) 작성이 아니면 "MM.DD HH:mm 작성"(날이 다르니 kstHm 이 날짜까지 적는다; 툴팁 = 자료 기준 시각, `kstHm(…, 0)` = 늘 날짜까지). */
  const stampText = $derived(
    stamp && part !== 'rest' && kstDay(Date.parse(report.created_at)) !== kstDay(now.minute) ? `${kstHm(report.created_at, now.minute)} 작성` : null,
  );

  /** 그릴 표와 원인 줄(라이브가 그리는 것 제외) — 절 값과 같은 규칙(`tableParts`). */
  const parts = $derived(sec && rest && tables ? tableParts(sec.id, sec.tables, report.tables, sec.inputs, liveTables) : NO_PARTS);

  /** 이 부분에 그릴 것이 하나도 없으면 줄 자체를 그리지 않는다(빈 선만 남지 않게). */
  const empty = $derived(
    !groups ||
      (stampText === null &&
        !(lead && (groups.views.length > 0 || groups.points.length > 0)) &&
        !(rest && groups.body.length > 0) &&
        partsEmpty(parts)),
  );

  function failTip(s: ReportSentence): string {
    const t = reportSay('check', s.check.code);
    const details = s.check.details.length > 0 ? s.check.details.join(' · ') : null;
    return reportTip(t, details);
  }

  function unavailableText(s: ReportSentence): string {
    const text = s.text.trim();
    if (text.startsWith('확인 불가')) return text;
    return `확인 불가 — ${s.needs ?? text}`;
  }

  /** 문장 종류 표지 — 사실은 표지 없음, 가정·의견은 작게(모르는 종류는 원문). */
  function kindMark(s: ReportSentence): { text: string; tip: string; known: boolean } | null {
    if (s.kind === 'FACT' || s.kind === 'UNAVAILABLE' || s.role === 'VIEW') return null;
    const t = reportSay('kind', s.kind);
    return { text: t.text, tip: t.known ? `LLM 이 적은 문장 종류 — ${t.text}` : reportTip(t), known: t.known };
  }
</script>

{#if sec && groups && !empty}
  <div class="rl">
    {#if stampText}<p class="stamp" use:tip={`자료 기준 ${kstHm(report.as_of, 0)}`}>{stampText}</p>{/if}

    {#if lead && groups.views.length > 0}
      <div class="views">
        <p class="head" use:tip={'AI 가 쓴 의견 — 봇의 선정 · 진입 · 사이징에 쓰이지 않음'}>AI 의견</p>
        {#each groups.views as s, i (i)}
          {@const hz = s.horizon !== null ? reportSay('horizon', s.horizon) : null}
          {@const st = s.stance !== null ? reportSay('stance', s.stance) : null}
          <p class="s view">
            {#if hz}<span class="hz" class:unknown={!hz.known} use:tip={hz.known ? null : reportTip(hz)}>{hz.text}</span>{/if}
            {#if st}<span class="stance" class:unknown={!st.known} use:tip={st.known ? 'LLM 의 관점 — 봇의 매매 판단이 아님' : reportTip(st)}>{st.text}</span>{/if}
            {@render sentence(s, stanceSplit(s.text, st?.known ? st.text : null))}
          </p>
        {/each}
      </div>
    {/if}

    {#if lead && groups.points.length > 0}
      <ol class="points">
        {#each groups.points as s, i (i)}
          <li class="s">{@render sentence(s, s.text)}</li>
        {/each}
      </ol>
    {/if}

    {#if rest && groups.body.length > 0}
      <div class="body">
        {#each groups.body as s, i (i)}
          <p class="s">{@render sentence(s, s.text)}</p>
        {/each}
      </div>
    {/if}

    <SectionTables {parts} evidence={report.evidence} {market} />
  </div>
{/if}

{#snippet sentence(s: ReportSentence, text: string)}
  {@const mark = kindMark(s)}
  {#if checkFailed(s)}
    {@const t = reportSay('checkShort', s.check.code)}
    <span class="fail" class:unknown={!t.known} use:tip={failTip(s)}>검증 실패 — {t.text}</span>
  {/if}
  {#if s.kind === 'UNAVAILABLE'}
    <span class="na" use:tip={s.needs ? `필요한 자료 — ${s.needs}` : null}>{unavailableText(s)}</span>
  {:else}
    <span class="tx">{text}</span>
  {/if}
  {#each s.evidence_ids as id, i (i)}<EvidenceChip {id} evidence={report.evidence} />{/each}
  {#if mark}<span class="mark" class:unknown={!mark.known} use:tip={mark.tip}>{mark.text}</span>{/if}
  {#if s.rewritten && !checkFailed(s)}<span class="mark" use:tip={'검사에 한 번 걸려 고쳐 쓴 문장 — 다시 검사해 통과'}>고쳐 씀</span>{/if}
{/snippet}

<style>
  .rl {
    display: grid;
    gap: 10px;
    min-width: 0;
    padding-top: 8px;
    border-top: 1px solid var(--line);
  }

  .stamp,
  .head {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .views {
    display: grid;
    gap: 4px;
  }

  .s {
    font-size: var(--fs-14);
    line-height: 1.6;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .hz {
    font-size: var(--fs-12);
    color: var(--ink3);
    margin-right: 6px;
  }

  .stance {
    font-weight: 600;
    margin-right: 6px;
  }

  .points {
    display: grid;
    gap: 4px;
    margin: 0;
    padding-left: 1.4em;
  }

  .points li::marker {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .body {
    display: grid;
    gap: 6px;
  }

  .fail {
    font-size: var(--fs-12);
    font-weight: 600;
    color: var(--warn);
    margin-right: 6px;
  }

  .na {
    color: var(--ink2);
  }

  .mark {
    font-size: var(--fs-12);
    color: var(--ink3);
    margin-left: 4px;
  }

  .unknown {
    font-family: var(--f-mono);
    font-size: 0.92em;
    color: var(--ink2);
  }
  /* 폰(≤ 760px): 사전에 없는 코드 글자도 13px 아래로 줄이지 않는다. */
  @media (max-width: 760px) {
    .unknown {
      font-size: max(13px, 0.92em);
    }
  }
</style>
