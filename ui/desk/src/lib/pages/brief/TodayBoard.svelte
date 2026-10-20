<script lang="ts">
  /**
   * 브리핑 · 오늘(정보구조 v2, 2026-10-21 정민님 — 옛 오늘 보드 + 세션 리포트를 하나로). TERDIEN v2 시안 V2BriefPre · V2BriefLive.
   * 단계(장전 · 장중 · 장마감)는 고른 시장의 백엔드 세션이 정하고(phase.ts — 거래소 달력 · 휴장 반영), 세그먼트로 바꿀 수 있다
   * (탭 세션에만 기억 · 세션이 넘어가면 자동으로 돌아감). 단계마다 구획 배치가 다르다:
   *   장전 · 장마감 = 요약 → 지수 → [방향 근거 · 시가 갭 · K200 옵션 | 야간·외부 · 후보 · 수급 · 보유] → 관심종목 현황 →
   *                  [시장 지도(섹터) · 핵심 이벤트 | 일정 달력] → 세션 리포트(장전 / 장마감 — 시장폭 · 지수 · 섹터 · 수급 차트)
   *   장중 = 요약 → 지수 → 집중 종목(진입선 근처) → [섹터 강도 · 보유 · 장중 급변 · 상위 · 새 후보 | 자동매매 · K200 옵션 · 핵심 이벤트]
   *          → 세션 리포트(장중)
   * 값은 전부 백엔드 것이고 구획은 자기 주제의 골격 · 오류를 스스로 그린다. 박스 없이 위 가는 선과 여백. 1100px 이하는 한 열.
   */
  import { untrack } from 'svelte';
  import { desk } from '../../data/client.svelte';
  import type { ReportKind } from '../../data/briefing';
  import { currentError } from '../../data/protocol';
  import type { BriefMarket } from '../../router.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import { listsQuery } from '../discover/listsQuery.svelte';
  import BriefLead from './BriefLead.svelte';
  import { BRIEF_PHASES, PHASE_LABEL, marketPhase, readManual, writeManual, type BriefPhase } from './phase';
  import './today.css';
  import AutoZone from './zones/AutoZone.svelte';
  import CandidateZone from './zones/CandidateZone.svelte';
  import DirectionZone from './zones/DirectionZone.svelte';
  import EventsTopZone from './zones/EventsTopZone.svelte';
  import ExternalZone from './zones/ExternalZone.svelte';
  import FlowZone from './zones/FlowZone.svelte';
  import FocusZone from './zones/FocusZone.svelte';
  import FreshZone from './zones/FreshZone.svelte';
  import GapZone from './zones/GapZone.svelte';
  import HoldingsZone from './zones/HoldingsZone.svelte';
  import InterestZone from './zones/InterestZone.svelte';
  import MapZone from './zones/MapZone.svelte';
  import MonthZone from './zones/MonthZone.svelte';
  import MoversZone from './zones/MoversZone.svelte';
  import OptionsZone from './zones/OptionsZone.svelte';
  import SectorZone from './zones/SectorZone.svelte';
  import SummaryZone from './zones/SummaryZone.svelte';
  import TempZone from './zones/TempZone.svelte';

  let { market }: { market: BriefMarket } = $props();

  const ms = $derived(desk.marketSession.env?.data ?? null);
  const pickAuto = $derived(marketPhase(ms, market, currentError(desk.marketSession)?.message ?? null));
  const auto = $derived(pickAuto.auto);
  let manual = $state<BriefPhase | null>(null);
  // 시장 · 자동 단계가 바뀌면 그 시장의 수동 선택을 다시 읽는다(세션이 넘어갔으면 버려진다).
  $effect(() => {
    manual = readManual(market, auto);
  });
  const phase = $derived<BriefPhase>(manual ?? auto ?? 'pre');
  function choose(p: BriefPhase) {
    manual = p === auto ? null : p;
    writeManual(market, manual, auto);
  }
  const PHASE_OPTIONS = BRIEF_PHASES.map((id) => ({ id, label: PHASE_LABEL[id] }));
  const REPORT_KIND: Record<BriefPhase, ReportKind> = { pre: 'PREMARKET', live: 'INTRADAY', close: 'POSTMARKET' };
  const SUMMARY_PHASE: Record<BriefPhase, 'PRE' | 'INTRADAY' | 'CLOSE'> = { pre: 'PRE', live: 'INTRADAY', close: 'CLOSE' };

  // 관심종목 현황 · 집중 종목 = 러너 세 목록(ui.lists.v1) — 이 화면이 열려 있는 동안 1분마다.
  // follow() 안의 load() 가 loading 을 읽고 쓰므로 추적 밖에서 부른다(안 그러면 효과가 자기 자신을 다시 깨워 무한 반복 — 10-21 실측).
  $effect(() => {
    const m = market;
    return untrack(() => listsQuery.follow(m));
  });
  const lists = $derived(listsQuery.env[market]);
  const listsError = $derived(listsQuery.error[market]);

  const loadReports = () => import('./ReportsTab.svelte');

  /** 폰(≤760px): 세션 요약 문단은 접어 두고 [펼치기]로 연다(TERDIEN 시안 PhoneBrief). */
  const phoneQuery = window.matchMedia('(max-width: 760px)');
  let phone = $state(phoneQuery.matches);
  $effect(() => {
    const on = (e: MediaQueryListEvent) => (phone = e.matches);
    phoneQuery.addEventListener('change', on);
    return () => phoneQuery.removeEventListener('change', on);
  });
  let summaryOpen = $state(false);
  let nightOpen = $state(false);
  const kr = $derived(market === 'KR');
</script>

<BriefLead {market} />

<div class="phase">
  <Segmented label="세션 단계" options={PHASE_OPTIONS} value={phase} onchange={choose} />
  <span class="note" class:manual={manual !== null}>
    {manual !== null ? '수동' : auto !== null ? '자동' : '자동 판정 불가'} · {pickAuto.note}
  </span>
  {#if manual !== null}<button type="button" class="back" onclick={() => choose(auto ?? 'pre')}>자동으로</button>{/if}
</div>

<div class="sum">
  <SummaryZone {market} phase={SUMMARY_PHASE[phase]} folded={phone && !summaryOpen} ontoggle={phone ? () => (summaryOpen = !summaryOpen) : undefined} />
</div>
<TempZone {market} />

{#if phase === 'live'}
  <FocusZone {market} env={lists} error={listsError} />
  <div class="cols">
    <div class="col l">
      <SectorZone {market} />
      <HoldingsZone {market} />
      <MoversZone {market} />
      <FreshZone {market} />
    </div>
    <div class="col r">
      <AutoZone {market} />
      <OptionsZone {market} compact />
      <EventsTopZone {market} />
    </div>
  </div>
{:else}
  <div class="cols">
    <div class="col l">
      <DirectionZone {market} {phase} />
      {#if kr}<GapZone />{/if}
      <OptionsZone {market} />
    </div>
    <div class="col r">
      {#if kr}<ExternalZone folded={phase === 'close' && !nightOpen} ontoggle={phase === 'close' ? () => (nightOpen = !nightOpen) : undefined} />{/if}
      <AutoZone {market} />
      <CandidateZone {market} />
      <p class="tv-gap"><span class="tv-tag">계약 공백</span><span>후보가 몰린 섹터 · 섹터 보유 상한(5종목) — 러너 후보 행에 섹터가 없고 상한 투영 계약이 없다</span></p>
      {#if kr}<FlowZone {market} />{/if}
      <HoldingsZone {market} />
    </div>
  </div>
  <InterestZone {market} env={lists} error={listsError} />
  <div class="cols">
    <div class="col l">
      <MapZone {market} />
      <EventsTopZone {market} />
    </div>
    <div class="col r">
      <MonthZone {market} />
    </div>
  </div>
{/if}

{#await loadReports()}
  <SkLines lines={6} />
{:then mod}
  <section id="brief-reports" class="reports" aria-label="세션 리포트">
    <mod.default {market} kind={REPORT_KIND[phase]} />
  </section>
{:catch e}
  <p class="err">세션 리포트를 불러오지 못함 — {e instanceof Error ? e.message : String(e)}</p>
{/await}

<style>
  .phase {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 14px;
    padding: 4px 0 8px;
  }

  .note {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .note.manual {
    color: var(--ink2);
  }

  .back {
    font: inherit;
    font-size: var(--fs-13);
    color: var(--pt);
    background: none;
    border: 0;
    padding: 0 6px;
    height: 28px;
    cursor: pointer;
  }

  .sum {
    min-width: 0;
  }

  /* 넓은 화면 = 두 열(왼쪽 2 · 오른쪽 1, 시안 .colL · .colR) — 열마다 따로 쌓여 짧은 칸 아래가 비지 않는다. */
  .cols {
    display: grid;
    grid-template-columns: minmax(0, 2fr) minmax(0, 1fr);
    gap: 0 40px;
    align-items: start;
    min-width: 0;
  }

  .col {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .reports {
    margin-top: var(--sp-24);
  }

  .err {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  @media (max-width: 1100px) {
    .cols {
      display: flex;
      flex-direction: column;
      align-items: stretch;
    }
  }
</style>
