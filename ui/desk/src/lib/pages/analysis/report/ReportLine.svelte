<script lang="ts">
  /**
   * 한 절의 "리포트 줄"(결정 D1 가 — 종목분석 한 문서, 절마다 라이브 값 아래 리포트) — `ui.company_report.v1` 의 그 절만 그린다.
   *
   * (a) 문장 순서대로: VIEW 는 머리 'LLM 의견 — 봇 판단과 무관' 한 번 + 기간(단기·중기·장기)·관점, POINT 는 번호 목록, 그 밖은 문단.
   *     확인 불가 문장은 '확인 불가 — …'(필요한 자료는 툴팁). 문장마다 근거 칩. 검사 실패(PASS 아님) 문장은 숨기지 않고 앞에
   *     '검증 실패 — {코드 말}'(세부는 툴팁).
   * (b) 이 절의 표 중 라이브 구획이 이미 그리는 것(`liveTables`)을 뺀 나머지 — 표 종류별 그리기는 ReportTable. 밸류에이션은
   *     배수의 기준(`valuation_basis` — PER·PBR·PSR 의 분모 하나)을 맨 앞에.
   * (c) 빈 것의 원인 한 줄씩: 빌더가 만들지 못한 표(같은 원인은 한 줄로 묶음), 없는 입력('○ {입력} 없음 · {원인}' — 표 줄이 이미
   *     말한 원인은 다시 쓰지 않음).
   * 절이 리포트에 없으면 아무것도 그리지 않는다. 오늘(KST) 작성이 아니면 맨 앞에 'MM.DD HH:mm 작성'.
   * `part` = 'lead'(의견·핵심 포인트만) · 'rest'(그 밖 문장·표·원인) · 'all' — 표지(ReportCover)가 사이에 적정가 표를 끼운다.
   */
  import {
    checkFailed,
    orderTables,
    sectionOf,
    sentenceGroups,
    stanceSplit,
    type CompanyReport,
    type ReportSentence,
    type ReportTableData,
  } from '../../../data/companyReport';
  import { layoutTable } from '../../../data/companyReportLayout';
  import { kstDay, kstHm } from '../../../format';
  import { causeView, reportSay, reportTip, type CauseView } from '../../../glossary-report';
  import { now } from '../../../now.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import EvidenceChip from './EvidenceChip.svelte';
  import ReportTable from './ReportTable.svelte';

  let {
    report,
    sectionId,
    market,
    liveTables = [],
    part = 'all',
    stamp = true,
  }: {
    report: CompanyReport;
    sectionId: string;
    market: 'KR' | 'US';
    /** 라이브 구획이 이미 그리는 표 id — 여기서는 그리지 않는다. */
    liveTables?: readonly string[];
    part?: 'all' | 'lead' | 'rest';
    /** 오늘이 아닌 작성 시각 머리를 이 줄에서 보일지(표지는 상태 줄이 이미 말한다). */
    stamp?: boolean;
  } = $props();

  const sec = $derived(sectionOf(report, sectionId));
  const groups = $derived(sec ? sentenceGroups(sec) : null);
  const lead = $derived(part !== 'rest');
  const rest = $derived(part !== 'lead');

  /** 오늘(KST) 작성이 아니면 "MM.DD HH:mm 작성"(날이 다르니 kstHm 이 날짜까지 적는다; 툴팁 = 자료 기준 시각, `kstHm(…, 0)` = 늘 날짜까지). */
  const stampText = $derived(
    stamp && part !== 'rest' && kstDay(Date.parse(report.created_at)) !== kstDay(now.minute) ? `${kstHm(report.created_at, now.minute)} 작성` : null,
  );

  /** 그릴 표(라이브가 그리는 것 제외) — 빌더가 만든 표, 만들지 못한 표(원인 줄로), 응답에서 빠진 표(형식 결함 · 원인 줄로). */
  const tableParts = $derived.by(() => {
    const drawn: ReportTableData[] = [];
    const gaps = new Map<string, { titles: string[]; cause: CauseView; code: string }>();
    const lost: string[] = [];
    if (!sec || !rest) return { drawn, gaps: [...gaps.values()], lost };
    for (const id of orderTables(sec.id, sec.tables)) {
      if (liveTables.includes(id)) continue;
      const t = report.tables.get(id);
      if (!t) {
        lost.push(layoutTable(id)?.title ?? id);
        continue;
      }
      if (t.blank) {
        const key = `${t.blank.code}\u0000${t.blank.detail}`;
        const g = gaps.get(key) ?? { titles: [], cause: causeView(t.blank), code: t.blank.code };
        g.titles.push(t.title);
        gaps.set(key, g);
        continue;
      }
      drawn.push(t);
    }
    return { drawn, gaps: [...gaps.values()], lost };
  });

  /** 없는 입력 줄 — 표 원인 줄이 이미 말한 원인 코드는 뺀다. */
  const missingInputs = $derived.by(() => {
    if (!sec || !rest) return [];
    const said = new Set(tableParts.gaps.map((g) => g.code));
    return sec.inputs.filter((i) => i.status !== 'OK' && !(i.cause && said.has(i.cause.code)));
  });

  /** 이 부분에 그릴 것이 하나도 없으면 줄 자체를 그리지 않는다(빈 선만 남지 않게). */
  const empty = $derived(
    !groups ||
      (stampText === null &&
        !(lead && (groups.views.length > 0 || groups.points.length > 0)) &&
        !(rest && groups.body.length > 0) &&
        tableParts.drawn.length === 0 &&
        tableParts.gaps.length === 0 &&
        tableParts.lost.length === 0 &&
        missingInputs.length === 0),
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
        <p class="head">LLM 의견 — 봇 판단과 무관</p>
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

    {#each tableParts.drawn as t (t.id)}
      <ReportTable table={t} evidence={report.evidence} {market} />
    {/each}

    {#if tableParts.gaps.length > 0 || tableParts.lost.length > 0 || missingInputs.length > 0}
      <ul class="gaps">
        {#each tableParts.gaps as g, i (i)}
          <li><span aria-hidden="true">○</span> {g.titles.join(', ')} — <span class:unknown={!g.cause.known} use:tip={g.cause.tip}>{g.cause.text}</span></li>
        {/each}
        {#each tableParts.lost as title, i (i)}
          <li><span aria-hidden="true">○</span> {title} — <span use:tip={'서버 응답의 이 표가 계약과 달라 화면이 뺌(형식 결함)'}>표를 읽지 못함</span></li>
        {/each}
        {#each missingInputs as inp (inp.id)}
          {@const name = reportSay('input', inp.id)}
          {@const why = inp.cause ? causeView(inp.cause) : null}
          <li>
            <span aria-hidden="true">○</span>
            <span class:unknown={!name.known} use:tip={name.known ? null : reportTip(name)}>{name.text}</span> 없음
            {#if why}· <span class:unknown={!why.known} use:tip={why.tip}>{why.text}</span>{:else}· 원인 없음(서버가 원인을 싣지 않음){/if}
          </li>
        {/each}
      </ul>
    {/if}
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

  .gaps {
    display: grid;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }
</style>
