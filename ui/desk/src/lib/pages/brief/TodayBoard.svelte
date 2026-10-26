<script lang="ts">
  /**
   * 브리핑 · 오늘(2026-10-25 재구성 — 승인 시안 BriefPC · Main, 정민님 "있을 거는 다 있게, 보유만 빼고"). 시장 탭(머리)의 세션 단계는
   * 백엔드 세션이 정하고(phase.ts briefPhases — 국장 장 끝나면 국장 = 장마감 · 미장 = 장전), 아래 한 줄에서 수동으로 바꿀 수 있다
   * (탭 세션에만 기억 · 세션이 넘어가면 자동으로 돌아감 — 10-21 정민님). 띠(위→아래, 상자 없이 가는 선과 여백):
   *   0 지수 띠(두 시장)
   *   1 [세션 요약 · 시장 방향 근거 | 야간·외부 · 자동매매] — 시가 갭은 10-26 뺐다(검증된 예보 모델 없음). 세션 요약 · 야간·외부 ·
   *     관심종목은 그릴 값이 없으면(지난 세션 요약 · 행 0 · 관심 0) 구획째 서지 않는다(10-26 정민님 폰 점검).
   *   2 K200 옵션(국장 — 미결제 막대 · IV · 월물 표 · 해석 칸)
   *   3 [수급 | 러너 후보 진입선 가까운 순 · 새 후보 · 관심종목]
   *   4 [시장 지도(트리맵) | 급변 · 상위 · 섹터 강도]
   *   5 [공시 | 뉴스 · 인물 발표 | 핵심 이벤트 · 달력]
   * 단계는 구획 안의 문구만 바꾼다(방향 근거 제목 · 세션 요약 단계 · 야간·외부 접힘) — 구획은 모든 단계에서 선다. 보유는 브리핑에 없다
   * (정민님 10-25). 1100px 이하 = 한 열(폰 순서 = 시안 Main), 폰은 긴 구획을 [자세히]로 접는다(Zone).
   * 값은 전부 백엔드 것이고 구획은 자기 주제의 골격 · 오류를 스스로 그린다.
   */
  import { untrack } from 'svelte';
  import { desk } from '../../data/client.svelte';
  import { currentError } from '../../data/protocol';
  import type { BriefMarket } from '../../router.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import { listsQuery } from '../discover/listsQuery.svelte';
  import { BRIEF_PHASES, PHASE_LABEL, briefPhases, readManual, writeManual, type BriefPhase } from './phase';
  import './today.css';
  import AutoZone from './zones/AutoZone.svelte';
  import DirectionZone from './zones/DirectionZone.svelte';
  import EventListZone from './zones/EventListZone.svelte';
  import EventsTopZone from './zones/EventsTopZone.svelte';
  import ExternalZone from './zones/ExternalZone.svelte';
  import FlowZone from './zones/FlowZone.svelte';
  import FocusZone from './zones/FocusZone.svelte';
  import FreshZone from './zones/FreshZone.svelte';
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
  const pickAuto = $derived(briefPhases(ms, currentError(desk.marketSession)?.message ?? null)[market]);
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
  const SUMMARY_PHASE: Record<BriefPhase, 'PRE' | 'INTRADAY' | 'CLOSE'> = { pre: 'PRE', live: 'INTRADAY', close: 'CLOSE' };

  // 러너 후보 · 관심종목 = 러너 세 목록(ui.lists.v1) — 이 화면이 열려 있는 동안 1분마다.
  // follow() 안의 load() 가 loading 을 읽고 쓰므로 추적 밖에서 부른다(안 그러면 효과가 자기 자신을 다시 깨워 무한 반복 — 10-21 실측).
  $effect(() => {
    const m = market;
    return untrack(() => listsQuery.follow(m));
  });
  const lists = $derived(listsQuery.env[market]);
  const listsError = $derived(listsQuery.error[market]);

  let nightOpen = $state(false);
  const kr = $derived(market === 'KR');
</script>

<div class="phase">
  <span class="pl">세션 단계</span>
  <Segmented label="세션 단계" options={PHASE_OPTIONS} value={phase} onchange={choose} />
  <span class="note" class:manual={manual !== null}>
    {manual !== null ? '수동' : auto !== null ? '자동' : '자동 판정 불가'} · {pickAuto.note}
  </span>
  {#if manual !== null}<button type="button" class="back" onclick={() => choose(auto ?? 'pre')}>자동으로</button>{/if}
</div>

<div class="board">
  <div class="band strip">
    <TempZone {market} />
  </div>

  <div class="band b1">
    <div class="col">
      <SummaryZone {market} phase={SUMMARY_PHASE[phase]} />
      <DirectionZone {market} {phase} />
    </div>
    <div class="col">
      {#if kr}<ExternalZone folded={phase === 'close' && !nightOpen} ontoggle={phase === 'close' ? () => (nightOpen = !nightOpen) : undefined} />{/if}
      <AutoZone {market} />
    </div>
  </div>

  {#if kr}
    <div class="band one">
      <div class="col"><OptionsZone /></div>
    </div>
  {/if}

  <!-- 수급은 국장만(미장 투자자 수급 원천 없음 — FlowZone 사유) — 미장은 후보가 왼쪽, 새 후보 · 관심종목이 오른쪽. -->
  <div class="band b3">
    {#if kr}
      <div class="col">
        <FlowZone {market} />
      </div>
      <div class="col">
        <FocusZone {market} env={lists} error={listsError} />
        <FreshZone {market} />
        <InterestZone {market} env={lists} error={listsError} />
      </div>
    {:else}
      <div class="col">
        <FocusZone {market} env={lists} error={listsError} />
      </div>
      <div class="col">
        <FreshZone {market} />
        <InterestZone {market} env={lists} error={listsError} />
      </div>
    {/if}
  </div>

  <div class="band b4">
    <div class="col">
      <MapZone {market} />
    </div>
    <div class="col">
      <MoversZone {market} />
      <SectorZone {market} />
    </div>
  </div>

  <div class="band b5">
    <div class="col">
      <EventListZone {market} kind="filing" />
    </div>
    <div class="col">
      <EventListZone {market} kind="news" />
    </div>
    <div class="col">
      <EventsTopZone {market} />
      <MonthZone {market} />
    </div>
  </div>
</div>

<style>
  .phase {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 16px;
    padding: 0 0 16px;
  }

  .pl {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .note {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .note.manual {
    color: var(--ink2);
  }

  .back {
    font: inherit;
    font-size: var(--fs-12);
    color: var(--pt);
    background: none;
    border: 0;
    padding: 0 8px;
    min-height: 32px;
    cursor: pointer;
  }

  /* 띠 = 위 가는 선 한 줄, 열 = 사이 가는 세로선(시안 BriefPC). 상자 없음. 본문 15 · 표 14 · 보조 12(today.css). */
  .board {
    display: grid;
    min-width: 0;
    font-size: 15px;
  }

  .band {
    display: grid;
    min-width: 0;
    border-top: 1px solid var(--line);
  }

  .band.strip {
    padding: 16px 0;
  }

  .b1 {
    grid-template-columns: minmax(0, 1.4fr) minmax(0, 1fr);
  }

  .one {
    grid-template-columns: minmax(0, 1fr);
  }

  .b3 {
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
  }

  .b4 {
    grid-template-columns: minmax(0, 2fr) minmax(0, 1fr);
  }

  .b5 {
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr) minmax(320px, 0.9fr);
  }

  .col {
    display: flex;
    flex-direction: column;
    gap: 24px;
    min-width: 0;
    padding: 24px;
  }

  .col:first-child {
    padding-left: 0;
  }

  .col:last-child {
    padding-right: 0;
  }

  .col + .col {
    border-left: 1px solid var(--line);
  }

  /* 1280px 근처 = 띠 5 를 두 열(공시 · 뉴스 | 이벤트 · 달력 아래로). */
  @media (max-width: 1360px) {
    .b5 {
      grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    }

    .b5 > .col:last-child {
      grid-column: 1 / -1;
      border-left: 0;
      border-top: 1px solid var(--line);
      padding-left: 0;
      display: grid;
      grid-template-columns: minmax(0, 1fr) minmax(320px, 0.8fr);
      gap: 24px 48px;
      align-items: start;
    }
  }

  /* 한 열(1100px 이하) — 열 사이 세로선 대신 위 가는 선. */
  @media (max-width: 1100px) {
    .band,
    .b5 > .col:last-child {
      display: flex;
      flex-direction: column;
      align-items: stretch;
    }

    .col,
    .col:first-child,
    .col:last-child {
      padding: 24px 0;
    }

    .col + .col {
      border-left: 0;
      border-top: 1px solid var(--line);
    }
  }

  @media (max-width: 760px) {
    .col,
    .col:first-child,
    .col:last-child {
      padding: 16px 0;
      gap: 16px;
    }

    /* 폰 글자 하한 13px(2026-10-26 폰 문법) — 구획 · 시트 안의 보조 글자(--fs-12)를 보조 크기로. 시트도 구획 아래에 그려져 같이 받는다. */
    .board,
    .phase {
      --fs-12: var(--fs-aux);
    }

    .back {
      min-height: 44px;
    }
  }
</style>
