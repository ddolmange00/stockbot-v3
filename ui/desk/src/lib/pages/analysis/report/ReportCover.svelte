<script lang="ts">
  /**
   * 투자 요약 표지(plan/impl/COMPANY-REPORT.md §1 `cover`, §6 "cover 첫 장") — 증권사 리포트 첫 장의 순서로:
   * 단·중·장기 의견(VIEW, 'LLM 의견 — 봇 판단과 무관' + 관점) → 핵심 포인트 3(POINT) → 시나리오별 적정가(약세 · 기본 · 강세와
   * 현재가 대비 괴리 — 값이 우리 가정(D)이면 표 머리에 '우리 가정') → 요약 문장·나머지 표지 표(주가 정보·가정 표)·빈 원인.
   * 문장과 표 그리기는 ReportLine · ReportTable 그대로(같은 칩·같은 검증 실패 표지). 표지가 리포트에 없으면 아무것도 그리지 않는다.
   * 작성 시각은 바로 위 상태 줄(ReportStatus)이 말하므로 여기서는 되풀이하지 않는다.
   */
  import { sectionOf, type CompanyReport } from '../../../data/companyReport';
  import ReportLine from './ReportLine.svelte';
  import ReportTable from './ReportTable.svelte';

  /** 표지 머리에 끼우는 표 — 적정가는 의견·포인트 바로 아래. */
  const FAIR_VALUE = 'cover_fair_value';

  let {
    report,
    market,
    liveTables = [],
  }: {
    report: CompanyReport;
    market: 'KR' | 'US';
    /** 라이브 구획(투자 요약)이 이미 그리는 표 id — 여기서는 그리지 않는다. */
    liveTables?: readonly string[];
  } = $props();

  const sec = $derived(sectionOf(report, 'cover'));
  const fair = $derived(sec?.tables.includes(FAIR_VALUE) && !liveTables.includes(FAIR_VALUE) ? (report.tables.get(FAIR_VALUE) ?? null) : null);
  /** 적정가 표를 위에서 그렸을 때만 아래에서 뺀다(응답에서 빠진 표면 아래 원인 줄이 "표를 읽지 못함"을 말한다). */
  const restLive = $derived(fair ? [...liveTables, FAIR_VALUE] : liveTables);
</script>

{#if sec}
  <section class="cover" aria-label="리포트 투자 요약">
    <ReportLine {report} sectionId="cover" {market} part="lead" stamp={false} />
    {#if fair}<ReportTable table={fair} evidence={report.evidence} {market} />{/if}
    <ReportLine {report} sectionId="cover" {market} part="rest" liveTables={restLive} />
  </section>
{/if}

<style>
  .cover {
    display: grid;
    gap: 12px;
    min-width: 0;
  }
</style>
