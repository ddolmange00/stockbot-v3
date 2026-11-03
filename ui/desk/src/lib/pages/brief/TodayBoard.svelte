<script lang="ts">
  /**
   * 브리핑 · 오늘(2026-11-01 시안 A '판독 먼저' — 정민님 선택, DESK-1101 §5-2 · §5-10 · RUN P2-4). 시장 탭(머리)의 세션 단계는 백엔드
   * 세션이 정하고(phase.ts briefPhases — 국장 장 끝나면 국장 = 장마감 · 미장 = 장전), 아래 한 줄에서 수동으로 바꿀 수 있다
   * (탭 세션에만 기억 · 세션이 넘어가면 자동으로 돌아감 — 10-21 정민님). 띠(위→아래, 상자 없이 가는 선과 여백 — board.ts boardAreas):
   *   0 그 시장의 지수 타일 + 작은 차트(+ 둘째 줄 — 국장 = 시장 폭 · VKOSPI · 공탐지수 …, 미장 = 미장 시장 폭; 11-03 today.ts tileKeys)
   *   1 [AI 시장 판독(이 세션 것이 없으면 가장 최근 판독 + 그 날짜, 그것도 없으면 규칙 판정) 7 | 방향 근거 격자 + K200 풋/콜 한 줄 → 파생 탭 · 야간·외부 5]
   *   2 수급 누적 꺾은선(국장 — 코스피 | 코스닥)
   *   3 [시장 지도 9 | 업종 강도 3]
   *   4 [오늘 후보(러너 깔때기 한 줄 + 종목당 한 줄) · 새 후보 · 관심종목 7 | 장중 급변 5]
   *   5 [공시 | 뉴스 · 인물 발표 | 핵심 이벤트 · 달력]
   * 옵션 체인(옛 K200 옵션 띠)은 파생 탭이 정본 — 오늘은 방향 근거의 풋/콜 한 줄. 단계는 구획 안의 문구만 바꾼다(방향 근거 제목 · 야간·외부
   * 접힘). 보유는 브리핑에 없다(정민님 10-25). 1100px 이하 = 한 열(폰 순서 = 같은 순서), 폰은 긴 구획을 [전체 보기] 시트로(Zone).
   * AI 최종 선정 답(`ui.ai_selection.v1` — 요청 모델)은 여기서 1분마다 한 번 받아 판독 · 오늘 후보가 같이 쓴다.
   * 값은 전부 백엔드 것이고 구획은 자기 주제의 골격 · 오류를 스스로 그린다.
   */
  import { untrack } from 'svelte';
  import type { AiSelectionData } from '../../data/aiSelection';
  import { desk, requestRuntime } from '../../data/client.svelte';
  import { currentError, type FetchError } from '../../data/protocol';
  import { now } from '../../now.svelte';
  import type { BriefMarket } from '../../router.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import { BRIEF_STAGES } from '../auto/candidateLedger';
  import { listsQuery } from '../discover/listsQuery.svelte';
  import { BRIEF_PHASES, PHASE_LABEL, briefPhases, readManual, writeManual, type BriefPhase } from './phase';
  import type { PrevRead } from './readView';
  import './today.css';
  import CandZone from './zones/CandZone.svelte';
  import DirectionZone from './zones/DirectionZone.svelte';
  import EventListZone from './zones/EventListZone.svelte';
  import EventsTopZone from './zones/EventsTopZone.svelte';
  import ExternalZone from './zones/ExternalZone.svelte';
  import FlowZone from './zones/FlowZone.svelte';
  import FreshZone from './zones/FreshZone.svelte';
  import InterestZone from './zones/InterestZone.svelte';
  import MapZone from './zones/MapZone.svelte';
  import MonthZone from './zones/MonthZone.svelte';
  import MoversZone from './zones/MoversZone.svelte';
  import ReadZone from './zones/ReadZone.svelte';
  import SectorZone from './zones/SectorZone.svelte';
  import TilesZone from './zones/TilesZone.svelte';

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

  // 후보 장부(`ui.ai_selection.v1` — 아직 진입할 수 있는 단계만, 머리에 시장 판독) — 요청 모델, 처음 · 시장이 바뀔 때 · 분마다 다시 읽는다.
  // 판독 · 오늘 후보가 같은 답을 쓴다(자동매매 › 후보 · 종목 화면과 같은 장부 행).
  let ai = $state.raw<AiSelectionData | null>(null);
  let aiError = $state<FetchError | null>(null);
  let aiSeq = 0;
  function loadAi() {
    const mine = ++aiSeq;
    const m = market;
    void requestRuntime({ kind: 'aiSelection', market: m, stages: BRIEF_STAGES }).then((outcome) => {
      if (mine !== aiSeq) return;
      if (outcome.kind === 'error') {
        aiError = outcome.error;
        return;
      }
      aiError = null;
      if (outcome.env.schema === 'ui.ai_selection.v1' && outcome.env.data.market === m) ai = outcome.env.data;
    });
  }
  const beat = $derived(Math.floor(now.ms / 60_000));
  $effect(() => {
    void beat;
    void market;
    untrack(loadAi);
  });

  // 이 세션 판독이 아직 없으면(장 마감 뒤 서버 기본 세션이 다음 세션) 서버가 알려 준 지난 세션(`previous_session`)의 판독을 한 번 받는다 —
  // 지난 세션 저장본은 바뀌지 않으므로 세션이 같으면 다시 묻지 않는다(실패만 분마다 다시). 판독 구획이 그 날짜와 함께 보인다(readView.ts).
  let aiPrev = $state.raw<PrevRead | null>(null);
  let prevSeq = 0;
  const prevAsk = $derived(ai !== null && ai.market === market && ai.market_read === null && ai.previous_session !== null ? `${market}|${ai.previous_session}` : null);
  function loadPrev(ask: string | null) {
    const mine = ++prevSeq;
    if (ask === null) {
      aiPrev = null;
      return;
    }
    const [m, session] = ask.split('|') as [BriefMarket, string];
    aiPrev = { session, data: null, error: null };
    void requestRuntime({ kind: 'aiSelection', market: m, session, stages: BRIEF_STAGES }).then((outcome) => {
      if (mine !== prevSeq) return;
      if (outcome.kind === 'error') aiPrev = { session, data: null, error: outcome.error.message };
      else if (outcome.env.schema === 'ui.ai_selection.v1' && outcome.env.data.market === m) aiPrev = { session, data: outcome.env.data, error: null };
    });
  }
  $effect(() => {
    const ask = prevAsk;
    untrack(() => loadPrev(ask));
  });
  $effect(() => {
    void beat;
    untrack(() => {
      if (aiPrev?.error && prevAsk !== null) loadPrev(prevAsk);
    });
  });

  // 관심종목 = 러너 세 목록(ui.lists.v1) — 이 화면이 열려 있는 동안 1분마다. 오늘 후보는 후보 장부(위).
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
    <TilesZone {market} {phase} />
  </div>

  <div class="band b1">
    <div class="col">
      <ReadZone {market} {phase} {ai} error={aiError} prev={aiPrev} />
    </div>
    <div class="col">
      <DirectionZone {market} {phase} />
      {#if kr}<ExternalZone folded={phase === 'close' && !nightOpen} ontoggle={phase === 'close' ? () => (nightOpen = !nightOpen) : undefined} />{/if}
    </div>
  </div>

  <!-- 수급은 국장만(미장 투자자 수급 원천 없음 — FlowZone 사유). -->
  {#if kr}
    <div class="band one">
      <div class="col">
        <FlowZone {market} />
      </div>
    </div>
  {/if}

  <div class="band b3">
    <div class="col">
      <MapZone {market} />
    </div>
    <div class="col">
      <SectorZone {market} />
    </div>
  </div>

  <div class="band b4">
    <div class="col">
      <CandZone {market} {ai} {aiError} />
      <FreshZone {market} />
      <InterestZone {market} env={lists} error={listsError} />
    </div>
    <div class="col">
      <MoversZone {market} />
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

  /* 시안 A 12칸 비율 — 판독 7 | 근거 5 · 지도 9 | 업종 강도 3 · 후보 7 | 급변 5. */
  .b1 {
    grid-template-columns: minmax(0, 7fr) minmax(0, 5fr);
  }

  .one {
    grid-template-columns: minmax(0, 1fr);
  }

  .b3 {
    grid-template-columns: minmax(0, 9fr) minmax(0, 3fr);
  }

  .b4 {
    grid-template-columns: minmax(0, 7fr) minmax(0, 5fr);
  }

  /* 업종 강도 칸이 좁아지기 전(1360px 이하)엔 지도 8 | 강도 4. */
  @media (max-width: 1360px) {
    .b3 {
      grid-template-columns: minmax(0, 2fr) minmax(0, 1fr);
    }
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
