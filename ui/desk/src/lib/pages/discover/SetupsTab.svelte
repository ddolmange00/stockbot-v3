<script lang="ts">
  /**
   * 자동매매 › 셋업 = 오늘 후보 한 표(FIX-1021 B4 — 정민님 10-21 "셋업보드랑 진입선 근처를 굳이 왜 나눈거냐 … 타임라인도 왜 따로 … 열에다가
   * 표시해주면 될 거를"). 옛 진입선 근처(Z4) · 셋업 보드 · 보유(Z5) · 타임라인(Z7) 넷을 이 표 하나로 합쳤다. 원천 셋 — 일봉 셋업 표
   * `ui.setup_screen.v1` · 러너 목록 `ui.lists.v1`(워치 · 후보) · 러너의 열린 후보 `ui.discover.v1` runner(현재가 · 진입가 거리 · 시나리오) —
   * 을 러너 후보 id 로 이어 후보마다 한 행, 표에는 **한 종목 = 한 줄**(`setupsFlow.ts` groupBySymbol — 정민님 10-22: 같은 종목이 셋업마다
   * 여러 줄이던 것을 하나로). 줄의 칸 = 그 종목의 대표 셋업(가장 앞 묶음), 같은 종목의 셋업 전부는 줄 펼침 안에 셋업마다 한 줄.
   * - 열: 등급 · 셋업 · 상태(러너 진입 상태 한 뜻 — 대기 · 무장 · 발화 · 보유) · E · X · H · 현재가 · E까지(서버 단위) · 막힌 이유
   *   (`ui.runtime_gates.v1` 그 후보) · 최근(마지막 걸음 시각). 값이 없는 칸은 비운다(화면이 값을 만들지 않는다).
   * - 행 펼침 = (셋업이 둘 이상이면) 그 종목의 셋업 목록 + 대표 후보의 가격 사다리(`ui.scenario_board.v1` 의 그 행 — 시장마다 한 번 요청)
   *   + 세부(원형 · 버킷 · 자본 순위 · 러너 관문 · 목표 · 만료) + 그 종목 후보들의 타임라인(러너 사실 — `ui.runtime_auto.v1` timeline).
   * - 칩 `전체 · 워치 · 후보`(러너 목록 블록 — 기본 후보 + 워치) · `보유 n →` = 포트폴리오(보유 자세히는 포트폴리오에만). 주소 `?s=`.
   * - 거름 넷(셋업 · 타이밍 · 원형 · 버킷)은 서버가 건다. 시장(국장 · 미장)은 페이지 맨 위 한 곳(AutoPage).
   * - 폰(정민님 10-26 "모바일은 … 조밀조밀 보여줄 필요가 없을거같다 눈만 아프고 전달도 안되더라"): 한 종목 = 한 행(`PhoneRow` — 앞 원 · 이름 |
   *   진입까지, 회색 한 줄 = 셋업 · 상태). 10-27 폰 문법(정민님 "저런느낌좋아" — 30행이 구분 없이 이어지던 것): 묶음(보유 · 후보 · 워치 ·
   *   목록 읽지 못함 · 셋업만 — 표의 정렬 순서) 머리 밑에 앞 몇 줄 + [더 보기](30행씩), 묶음 안 순서 = 서버 순서. 행을 누르면 아래 시트 =
   *   칸 전부(`FactList`) + 펼침 내용(다른 셋업 · 가격 사다리 · 러너 기록 · 후보 기록). 거름 넷 · 셋업 표 요약은 [거르기] 시트, 빠진 종목은
   *   한 행 → 시트. 데스크 폭은 표 그대로.
   */
  import { untrack } from 'svelte';
  import type { DetailRequest } from '../../data/scenarioRequest';
  import type { DiscoverMarket } from '../../data/discover';
  import { demandTopics, desk, exposeLive, requestRuntime } from '../../data/client.svelte';
  import { reasonText } from '../../blank';
  import { currentError, describeError, type FetchError } from '../../data/protocol';
  import { droppedToday, type ListMove } from '../../data/lists';
  import type { TimelineRow } from '../../data/runtime';
  import type { BoardCandidate, ScenarioBoardData } from '../../data/scenarioBoard';
  import type { SetupScreenData } from '../../data/setups';
  import { kstHm, kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { portfolioPath } from '../../nav';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import Sheet from '../../shell/Sheet.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import FactList from '../../widgets/FactList.svelte';
  import PhoneHead from '../../widgets/PhoneHead.svelte';
  import { firstShown, groupInOrder, moreLabel, nextShown } from '../../widgets/phoneList';
  import PhoneMore from '../../widgets/PhoneMore.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Term from '../../widgets/Term.svelte';
  import { setupFocus } from '../analysis/setupFocus.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import { gateCell } from '../auto/gates';
  import { leadOf } from '../auto/ledgerPhone';
  import { GatesNow } from '../auto/gatesNow.svelte';
  import ScenarioBoard from '../auto/ScenarioBoard.svelte';
  import Section from '../auto/Section.svelte';
  import { decimalText } from '../auto/view';
  import { DetailQuery } from './detail.svelte';
  import { listsQuery } from './listsQuery.svelte';
  import { runnerRows, topicCutOf } from './runnerRows.svelte';
  import { FILTERS, NO_FILTERS, activeFilters, filterOptions, runnerSourceLine, summaryLine, type FilterKey, type Filters } from './setupScreen';
  import {
    CHIPS,
    CHIP_LABEL,
    allCountText,
    chipCounts,
    chipsFromParam,
    chipsParam,
    defaultChips,
    filterByChips,
    flowTarget,
    flowView,
    groupBySymbol,
    mergeRows,
    phoneFacts,
    phoneLine,
    pressChip,
    sortRows,
    type Chip,
    type FlowRow,
    type FlowRowView,
  } from './setupsFlow';
  import { discoverState as st } from './state.svelte';

  type SetupsRequest = Extract<DetailRequest, { kind: 'setups' }>;

  let {
    timeline = null,
    trigger = '',
  }: {
    /** 러너 사실 시간순(`ui.runtime_auto.v1` timeline) — 행 펼침이 그 후보 것만. 러너 원천을 못 받았으면 null. */
    timeline?: readonly TimelineRow[] | null;
    /** 러너 원천 판(snapshot) — 바뀌면 펼친 행의 가격 사다리를 다시 읽는다. */
    trigger?: string;
  } = $props();

  st.fromUrl();
  // 이미 이 탭에 있는데 다른 칩 · 시장 주소로 오면(브리핑 "전체 →" 등) 그 칩 · 시장으로.
  $effect(() => {
    void router.route;
    untrack(() => {
      const c = chipsFromParam(new URLSearchParams(location.search).get('s'));
      if (c) chosen = c;
      st.fromUrl();
    });
  });
  const market = $derived<DiscoverMarket>(st.market);
  let filters = $state<Filters>({ ...NO_FILTERS });
  /** 고른 칩 — 주소 `?s=` 또는 누른 칩. null = 기본 칩(후보 + 워치, 둘 다 0 이면 전체). */
  let chosen = $state<Chip[] | null>(typeof location === 'undefined' ? null : chipsFromParam(new URLSearchParams(location.search).get('s')));

  const q = new DetailQuery<SetupsRequest>();
  const req = $derived<SetupsRequest>({ kind: 'setups', market, ...filters });
  $effect(() => q.set(req));
  // 추적 밖에서 — 목록 조회의 받는 중 표지 쓰기가 이 효과를 다시 깨우지 않게(효과는 시장에만 묶인다).
  $effect(() => {
    const m = market;
    return untrack(() => listsQuery.follow(m));
  });

  // 막힌 이유 — 러너 게이트 미리보기(`ui.runtime_gates.v1`), 1분 박자로 다시 읽는다.
  const gates = new GatesNow();
  const gatesBeat = $derived(`${market}|${Math.floor(now.ms / 60_000)}`);
  $effect(() => {
    void gatesBeat;
    gates.load(market);
  });

  const env = $derived(q.state.env);
  const data = $derived(env?.data.market === market ? env.data : null);
  const lists = $derived(listsQuery.env[market]?.data ?? null);
  const listsError = $derived(listsQuery.error[market]);
  // 러너의 열린 후보(모든 열린 레인 — 현재가 · 진입가 거리 · 시나리오) — 그 시장 발굴 주제(`ui.discover.v1`).
  $effect(() => demandTopics(`discover-${market}`, [market === 'KR' ? 'discoverKr' : 'discoverUs']));
  const openTopic = $derived(market === 'KR' ? desk.discoverKr : desk.discoverUs);
  // 주제가 열린 후보를 잘랐으면(최근 200건) 전부를 쪽으로 받는다(`ui.runner_rows.v1`, 1분마다). 잘림 여부(참·거짓)에만 묶는다 —
  // 주제는 틱마다 새 객체라 잘림 표지 자체에 묶으면 틱마다 다시 받는다.
  const needFull = $derived(topicCutOf(openTopic.env, market) !== null);
  $effect(() => {
    if (!needFull) return;
    const m = market;
    return untrack(() => runnerRows.follow(m));
  });
  const openRows = $derived(runnerRows.rows(market));
  /** 열린 후보를 못 받은 까닭 — 받는 중이면 null. */
  const openBlank = $derived.by(() => {
    const r = openTopic.env?.data.runner;
    if (r && r.rows === null) return reasonText(r.blank_reason ?? r.runtime_source.blank_reason, r.runtime_source.status);
    const err = currentError(openTopic);
    if (!openTopic.env && err) return `러너 열린 후보를 받지 못함 — ${err.message}`;
    return null;
  });
  const openSettled = $derived(openTopic.env !== null || currentError(openTopic) !== null);
  const summary = $derived(data ? summaryLine(data) : null);
  const active = $derived(activeFilters(filters));
  const runnerLine = $derived(data ? runnerSourceLine(data) : null);
  const meta = $derived.by(() => {
    if (!data?.as_of) return null;
    // 화면 = 어느 장 종가로 판정한 표인지 한 마디(정민님 10-26 — 스캔 · 러너 시각과 받은 수를 줄줄이 늘어놓지 않음). 나머지는 툴팁.
    const tip = [
      `판정 세션 ${data.as_of}`,
      data.source.run_ts ? `스캔 ${kstStamp(data.source.run_ts, now.minute)}` : null,
      lists?.as_of ? `봇 목록 ${kstStamp(lists.as_of, now.minute)}` : null,
      runnerCut ? `봇 열린 후보 ${runnerCut.total_count ?? '—'}건 중 최근 ${runnerCut.shown}건만 받음` : null,
      data.rule_version ? `검색식 규칙 ${data.rule_version}` : null,
    ].filter(Boolean);
    return { tone: 'muted' as const, text: `${data.as_of.slice(5).replace('-', '.')} 종가 기준`, tip: tip.join(' · ') };
  });

  /** 러너 목록을 못 읽은 행의 칸 말 — 받는 중 · 읽지 못함(서버 사유). */
  const unread = $derived.by(() => {
    if (listsError) return { label: '목록 읽지 못함', tip: listsError };
    if (openBlank) return { label: '목록 읽지 못함', tip: openBlank };
    const nullBlock = lists ? [lists.candidate, lists.watch].find((b) => b.items === null) : undefined;
    if (nullBlock) return { label: '목록 읽지 못함', tip: nullBlock.blank_reason };
    return { label: '목록 받는 중', tip: null };
  });

  /**
   * 셋업 표(요청 때 계산 — 무거운 조회)를 받지 못했으면 봇 후보(목록 · 열린 후보)만으로 표를 그린다 — 블록 전체를 오류 한 줄로
   * 바꾸지 않는다(2026-10-26 05:39 미장 셋업 표 읽기 9.95초 → 제한 시간 '응답 없음'). 거름 넷은 셋업 표의 칸이라 그동안 쓸 수 없다.
   */
  const failed = $derived(q.state.error !== null && !data);
  const rowsSrc = $derived<Pick<SetupScreenData, 'rows'> | null>(data ?? (failed ? { rows: [] } : null));
  const merged = $derived<FlowRow[]>(rowsSrc ? sortRows(mergeRows(rowsSrc, lists, openRows, !active)) : []);
  const counts = $derived(chipCounts(merged));
  const chips = $derived<Chip[]>(chosen ?? defaultChips(counts));
  /** 기본 칩은 러너 목록 답(또는 그 오류)이 온 뒤에 정한다 — 셋업 표만 먼저 오면 전체로 그렸다가 후보 + 워치로 접히지 않게. */
  const settled = $derived(chosen !== null || ((lists !== null || listsError !== null) && openSettled));
  /** 한 종목 = 한 줄 — `views[0]` = 대표 셋업(줄의 칸), 나머지 = 같은 종목의 다른 셋업(펼침 안). */
  const shown = $derived<{ key: string; views: FlowRowView[] }[]>(
    groupBySymbol(filterByChips(merged, chips)).map((g) => ({ key: g.key, views: g.rows.map((r) => flowView(r, market, unread, now.minute)) })),
  );
  /** 오늘 목록에서 빠진 종목(서버 이동 사유) — 그 목록 칩을 볼 때만 회색 줄로. */
  const dropped = $derived.by(() => {
    if (active || !lists?.moves || (!chips.includes('ALL') && !chips.includes('WATCH') && !chips.includes('CANDIDATE'))) return [];
    const out: ListMove[] = [];
    if ((chips.includes('ALL') || chips.includes('CANDIDATE')) && lists.candidate.items) out.push(...droppedToday(lists.moves, 'CANDIDATE', lists.candidate.items));
    if ((chips.includes('ALL') || chips.includes('WATCH')) && lists.watch.items) out.push(...droppedToday(lists.moves, 'WATCH', lists.watch.items));
    return out;
  });

  // 보이는 후보 종목을 수집기가 오늘 분봉으로 받게 알린다(수요 알림만 — 판정 · 주문과 무관, 관심 탭과 같은 길). 줄의 화면 말(분마다
  // 다시 만듦)이 아니라 고른 줄의 종목 목록에 묶어, 목록이 바뀔 때만 다시 알린다.
  const liveSymbols = $derived([...new Set(filterByChips(merged, chips).flatMap((r) => { const c = r.screen?.symbol ?? r.list?.symbol ?? r.runner?.symbol ?? null; return c ? [c] : []; }))].join(','));
  $effect(() => {
    const symbols = liveSymbols ? liveSymbols.split(',') : [];
    if (!symbols.length) return;
    return exposeLive('LIST', symbols.map((symbol) => ({ market, symbol })));
  });
  /** 열린 후보가 아직 잘린 채인 경우 — 주제가 잘랐고 전부(쪽 합본)를 아직 못 받음: 받은 수 / 전체 수. */
  const runnerCut = $derived(runnerRows.cut(market));

  function setFilter(key: FilterKey, value: string) {
    filters = { ...filters, [key]: value || null };
  }

  /** 칩 — 고른 것을 주소 `?s=` 에 남긴다(히스토리를 늘리지 않음, 다른 쿼리는 그대로). */
  function press(c: Chip) {
    chosen = pressChip(chips, c);
    const params = new URLSearchParams(location.search);
    params.set('s', chipsParam(chosen));
    history.replaceState(history.state, '', `${location.pathname}?${params}`);
  }

  /** 행 이름을 그냥 눌렀을 때(새 탭·새 창이 아니면) — 차트가 그 셋업을 강조하도록 넘긴다. 이동은 앱 안 링크가 한다. */
  function focusRow(event: MouseEvent, key: string) {
    const r = merged.find((x) => x.key === key);
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || !r?.screen?.symbol) return;
    setupFocus.set(market, r.screen.symbol, r.screen);
  }

  function openRunner(event: Event, id: string | null) {
    const target = flowTarget({ candidateId: id });
    if (target) overlays.open('drawer', target, { returnFocus: event.currentTarget as HTMLElement });
  }

  // ── 행 펼침 — 가격 사다리(시장마다 한 번 요청, 러너 판이 바뀌면 다시) + 그 후보의 타임라인 ──
  let open = $state<Set<string>>(new Set());
  function toggle(key: string) {
    const next = new Set(open);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    open = next;
  }
  // ── 폰: 한 종목 시트(열린 동안 그 종목 줄을 쥔다 — 닫히는 동안에도 내용이 남게 열쇠는 지우지 않는다) · 거르기 시트 · 빠진 종목 시트 ·
  //    묶음(보유 · 후보 · 워치 · …)마다 앞 몇 줄 + [더 보기] 30행씩 ──
  const PAGE = 30;
  let sheetKey = $state<string | null>(null);
  let sheetOpen = $state(false);
  let filterOpen = $state(false);
  let goneOpen = $state(false);
  /** 묶음마다 펼친 줄 수(없으면 앞 몇 줄). */
  let shownBy = $state<Record<string, number>>({});
  // 칩 · 거름 · 시장이 바뀌면 묶음마다 앞 몇 줄부터.
  $effect(() => {
    void chips.join(',');
    void active;
    void market;
    shownBy = {};
  });
  /** 묶음 이름 — 표의 정렬 순서(보유 → 후보 → 워치 → 목록 읽지 못함 → 셋업만). */
  const GROUP_ORDER = ['HELD', 'CANDIDATE', 'WATCH', 'LIST_UNREAD', 'SETUP_ONLY'] as const;
  const groupLabel = (k: FlowRowView['group']) => (k === 'LIST_UNREAD' ? unread.label : k === 'SETUP_ONLY' ? '셋업만' : k === 'HELD' ? '보유' : CHIP_LABEL[k]);
  const phoneGroups = $derived(viewport.narrow ? groupInOrder(shown, (g) => g.views[0].group, GROUP_ORDER) : []);
  /** 묶음이 둘 이상이면 묶음마다 앞 5줄(묶음 머리가 한 화면에 함께 보이게), 하나면 앞 12줄. */
  const first = $derived(phoneGroups.length > 1 ? 5 : 12);
  const shownOf = (k: string, total: number) => shownBy[k] ?? firstShown(total, first);
  function moreIn(k: string, total: number) {
    shownBy = { ...shownBy, [k]: nextShown(total, shownOf(k, total), first, PAGE) };
  }
  const sheetGroup = $derived(sheetKey ? (shown.find((g) => g.key === sheetKey) ?? null) : null);
  function openSheet(key: string) {
    sheetKey = key;
    sheetOpen = true;
  }
  /** 시트 안에서 후보 기록 서랍을 열 때 — 시트를 닫고 연다(서랍이 시트 밑에 깔리지 않게). */
  function sheetRunner(id: string | null) {
    sheetOpen = false;
    const target = flowTarget({ candidateId: id });
    if (target) overlays.open('drawer', target, { returnFocus: null });
  }
  const stampOf = (iso: string) => kstStamp(iso, now.minute);
  const gateOf = (id: string | null) => (id ? gateCell(gates.data, gates.error, id, stampOf) : null);

  let board = $state.raw<ScenarioBoardData | null>(null);
  let boardError = $state.raw<FetchError | null>(null);
  let boardKey = '';
  let boardSeq = 0;
  $effect(() => {
    // 가격 사다리 — 데스크는 줄을 펼칠 때, 폰은 종목 시트를 열 때 읽는다.
    if (open.size === 0 && !sheetOpen) return;
    const key = `${market}|${trigger}`;
    if (key === boardKey) return;
    boardKey = key;
    const mine = ++boardSeq;
    const m = market;
    void requestRuntime({ kind: 'scenarioBoard', market: m }).then((outcome) => {
      if (mine !== boardSeq) return;
      if (outcome.kind === 'error') {
        boardError = outcome.error;
        return;
      }
      boardError = null;
      if (outcome.env.schema === 'ui.scenario_board.v1' && outcome.env.data.market === m) board = outcome.env.data;
    });
  });
  const boardRow = (id: string | null): BoardCandidate | null =>
    id && board?.market === market ? ((board.rows.find((r) => r.kind === 'CANDIDATE' && r.id === id) as BoardCandidate | undefined) ?? null) : null;
  /** 그 종목 후보들의 러너 사실(새 것 먼저 — 서버 순서). 체결은 서버가 후보 id 를 실은 것만. */
  const factsOf = (views: readonly FlowRowView[]): TimelineRow[] => {
    const ids = new Set(views.map((v) => v.candidateId).filter((x): x is string => x !== null));
    return ids.size && timeline ? timeline.filter((t) => t.candidate_id !== null && ids.has(t.candidate_id)) : [];
  };

  const truncated = $derived(data?.rows_total_count != null && data.rows_total_count > data.rows.length);
  /** 서버가 응답 상한으로 자른 목록 — 칩 수 뒤 `+`(받은 행만 셀 수 있다), 까닭 · 전체 수는 칩 툴팁. */
  const cutOf = (c: Chip) => (c === 'WATCH' ? (lists?.watch.cut ?? null) : c === 'CANDIDATE' ? (lists?.candidate.cut ?? runnerCut ?? null) : null);
  const chipCount = (c: Chip) => (c === 'ALL' ? allCountText(counts.ALL, truncated || runnerCut !== null) : allCountText(counts[c], cutOf(c) !== null));
  const chipTip = (c: Chip) => {
    if (c === 'ALL') return truncated && data ? `종목 수 — 셋업 표 ${data.rows_total_count}행 중 앞 ${data.rows.length}행만 받음` : '종목 수(한 종목 = 한 줄)';
    if (listsError) return listsError;
    const cut = cutOf(c);
    return cut ? `받은 ${cut.shown.toLocaleString('ko-KR')}건만 셈(전체 ${cut.total_count?.toLocaleString('ko-KR') ?? '—'}건)` : null;
  };
  /** 오늘 목록에서 빠진 종목 — 한 종목 한 번(같은 종목의 후보가 여럿 빠져도), 서버 순서. */
  const droppedNames = $derived.by(() => {
    const seen = new Set<string>();
    return dropped.filter((m) => {
      const k = m.symbol ?? m.instrument_id;
      if (seen.has(k)) return false;
      seen.add(k);
      return true;
    });
  });
  const COLS = 12;
</script>

<!-- 제목에 수를 두지 않는다 — 칩(전체 · 워치 · 후보)이 종목 수를 보인다(정민님 10-26: 제목 190 · 칩 후보 150 이 서로 다른 말로 읽힘). -->
{#snippet pick(f: (typeof FILTERS)[number])}
  <label class="pick">
    <span class="k">{f.label}</span>
    <select value={filters[f.key] ?? ''} onchange={(e) => setFilter(f.key, e.currentTarget.value)} disabled={!data}>
      <option value="">전체</option>
      {#each data ? filterOptions(data, f.key) : [] as o (o.value)}
        <option value={o.value}>{o.label}</option>
      {/each}
    </select>
  </label>
{/snippet}

<Section dense id="setups" title="오늘 셋업" {meta}>
  {#if !viewport.narrow}
    <div class="bar">
      {#each FILTERS as f (f.key)}{@render pick(f)}{/each}
    </div>
  {/if}

  <div class="chips" role="group" aria-label="목록">
    {#each CHIPS as c (c)}
      <button type="button" class="chip" aria-pressed={settled && chips.includes(c)} disabled={!rowsSrc || !settled} onclick={() => press(c)} use:tip={chipTip(c)}>
        {CHIP_LABEL[c]} <span class="tnum">{rowsSrc && settled ? chipCount(c) : '—'}</span>
      </button>
    {/each}
    {#if rowsSrc && settled && counts.HELD > 0}
      <a class="chip held" href={router.href(portfolioPath('paper'))} use:tip={'보유 자세히는 포트폴리오에서'}>보유 <span class="tnum">{counts.HELD}</span> →</a>
    {/if}
    {#if viewport.narrow}
      <!-- 폰: 거름 넷 · 셋업 표 요약은 [거르기] 시트(걸린 거름 수는 글자 옆). -->
      <button type="button" class="chip filt" aria-haspopup="dialog" aria-pressed={active !== null} disabled={!data} onclick={() => (filterOpen = true)}>
        거르기{#if active} <span class="tnum">{FILTERS.filter((f) => filters[f.key]).length}</span>{/if}
      </button>
    {/if}
  </div>

  {#if failed && q.state.error}
    <!-- 셋업 표만 못 받음 — 봇 후보 행은 아래 표에 그대로(거름 넷은 셋업 표의 칸이라 그동안 꺼짐). -->
    <p class="blank fail" use:tip={describeError(q.state.error)}>
      셋업 표를 받지 못함{#if q.state.pending} · 다시 받는 중{:else} · <button type="button" class="link" onclick={() => q.reload(req)}>다시 받기</button>{/if}
    </p>
  {/if}
  {#if !rowsSrc || !settled}
    {#if !failed}<SkLines lines={4} />{/if}
  {:else}
    {#if summary && !viewport.narrow}<p class="summary">{summary}</p>{/if}
    {#if runnerLine}<p class="blank" use:tip={runnerLine.tip}>{runnerLine.text}</p>{/if}
    {#if listsError && lists}<p class="blank" use:tip={listsError}>봇 목록 갱신 실패 · 직전 값</p>{/if}
    {#if shown.length === 0}
      {#if active}
        <p class="blank">조건에 맞는 셋업 없음 — 거름: {active}</p>
      {:else if merged.length}
        <p class="blank">{chips.map((c) => CHIP_LABEL[c]).join(' · ')} 없음</p>
      {:else}
        <p class="blank">오늘 후보 없음</p>
      {/if}
    {:else if viewport.narrow}
      <!-- 폰: 묶음 머리(묶음이 둘 이상일 때) + 한 종목 = 한 행(앞 원 · 이름 | 진입까지), 묶음마다 앞 몇 줄 + [더 보기]. 누르면 그 종목 시트. -->
      {#each phoneGroups as pg (pg.key)}
        {@const n = shownOf(pg.key, pg.items.length)}
        {@const ml = moreLabel(pg.items.length, n, first)}
        <!-- 머리에 수를 두지 않는다 — 수는 칩이 보이고, 두 목록에 다 든 종목은 앞 묶음(후보)에 한 번만 서서 칩 수와 다른 말로 읽힌다
             (정민님 10-26: 제목 190 · 칩 150). -->
        {#if phoneGroups.length > 1}<PhoneHead level="group" title={groupLabel(pg.key)} />{/if}
        <ul class="plist" aria-label="{groupLabel(pg.key)} {pg.items.length}종목">
          {#each pg.items.slice(0, n) as g (g.key)}
            {@const pl = phoneLine(g.views[0], g.views.length - 1)}
            <li><PhoneRow title={pl.title} aside={pl.aside} lead={leadOf(pl.title, g.views[0].code)} line={pl.line} lineTone={pl.lineTone} value={pl.value} note={pl.note} label="{pl.title} 셋업 자세히" onopen={() => openSheet(g.key)} /></li>
          {/each}
        </ul>
        {#if ml}<PhoneMore text={ml} onclick={() => moreIn(pg.key, pg.items.length)} />{/if}
      {/each}
    {:else}
      <div class="scroll">
        <table>
          <thead>
            <tr>
              <th scope="col" class="ex"><span class="sr">펼치기</span></th>
              <th scope="col">종목</th>
              <th scope="col" use:tip={'러너 목록 카드의 등급(트리거 전이면 미리보기) — 얼마나 크게 거는지, 진입 판정이 아님'}>등급</th>
              <th scope="col">셋업</th>
              <th scope="col" use:tip={'봇 진입 상태 — 대기 · 무장 · 발화 · 보유, 진입 시나리오 전이면 발견 · 관찰'}>상태</th>
              <th scope="col" class="num" use:tip={'진입가 — 러너 값(주문이 쓰는 값), 러너 값이 없으면 검색식 값'}>진입</th>
              <th scope="col" class="num" use:tip={'무효선 — 종가 판정'}>무효</th>
              <th scope="col" class="num" use:tip={'하드 손절'}>손절</th>
              <th scope="col" class="num">현재가</th>
              <th scope="col" class="num" use:tip={'진입가까지 — 러너 기준가 %, 러너 값이 없으면 목록 % · 검색식 ATR(서버 단위 그대로)'}>진입까지</th>
              <th scope="col" use:tip={'러너 계획기 게이트가 지금 트리거되면 무엇이라 하는지 — 기본(모의) 계좌 기준, 중재 · 주문 전(러너 게이트 미리보기)'}>막힌 이유</th>
              <th scope="col" class="num" use:tip={'그 러너 후보의 마지막 걸음 시각'}>최근</th>
            </tr>
          </thead>
          <tbody>
            {#each shown as g (g.key)}
              {@const v = g.views[0]}
              {@const isOpen = open.has(g.key)}
              {@const gate = v.candidateId ? gateCell(gates.data, gates.error, v.candidateId, (at) => kstStamp(at, now.minute)) : null}
              <tr class="row" class:on={isOpen}>
                <td class="ex">
                  <button type="button" class="exp" aria-expanded={isOpen} aria-label="{v.name} 펼치기" onclick={() => toggle(g.key)}>
                    <svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" aria-hidden="true"><path d="M9 6l6 6-6 6" /></svg>
                  </button>
                </td>
                <td class="who">
                  {#if v.href}<a href={router.href(v.href)} class="nm" onclick={(e) => focusRow(e, v.key)}>{v.name}</a>{:else}<span class="nm">{v.name}</span>{/if}
                  {#if v.code}<span class="code mono">{v.code}</span>{/if}
                </td>
                <td data-k="등급" class="grade ph-more" class:none={!v.grade.text || v.grade.text === '—'} use:tip={v.grade.tip}>{v.grade.text}</td>
                <td data-k="셋업" class="su" class:none={!v.setup.text && g.views.length <= 1} use:tip={v.setup.tip}>
                  <span class="setup">{v.setup.text}</span>{#if v.setup.sub}<span class="sub">{v.setup.sub}</span>{/if}
                  {#if g.views.length > 1}<button type="button" class="more-setups" aria-expanded={isOpen} onclick={() => toggle(g.key)}>외 셋업 {g.views.length - 1}</button>{/if}
                </td>
                <td data-k="상태" class="st" class:none={!v.state.text}>
                  {#if v.state.code === 'ACTIVE'}
                    <a class="state on" href={router.href(portfolioPath('paper'))} use:tip={'보유 — 자세히는 포트폴리오'}>{v.state.text} →</a>
                  {:else if v.candidateId && v.state.text}
                    <button type="button" class="state link" class:on={v.state.code !== null} onclick={(e) => openRunner(e, v.candidateId)} use:tip={v.state.tip}>{v.state.text}</button>
                  {:else}
                    <span class="state" use:tip={v.state.tip}>{v.state.text}</span>
                  {/if}
                </td>
                <td data-k="진입" class="num tnum e" class:none={!v.e.text} class:diff={v.e.differs} use:tip={v.e.tip}>{v.e.text}</td>
                <td data-k="무효" class="num tnum ph-more" class:none={!v.x.text} class:diff={v.x.differs} use:tip={v.x.tip}>{v.x.text}</td>
                <td data-k="손절" class="num tnum" class:none={!v.h.text} class:diff={v.h.differs} use:tip={v.h.tip}>{v.h.text}</td>
                <td data-k="현재가" class="num tnum" class:none={!v.price.text} class:stale={v.price.stale} use:tip={v.price.tip}>{v.price.text}</td>
                <td data-k="진입까지" class="num tnum dist" class:none={!v.dist.text} use:tip={v.dist.tip}>{v.dist.text}</td>
                <td data-k="막힌 이유" class="gate ph-more" class:none={!gate || gate.text === '—' || !gate.text} class:muted={gate?.tone === 'muted'} use:tip={gate?.tip ?? null}>{gate && gate.text !== '—' ? gate.text : ''}</td>
                <td data-k="최근" class="num tnum when ph-more" class:none={!v.lastAt} use:tip={v.lastAt ? kstStamp(v.lastAt, now.minute) : null}>{v.lastAt ? kstHm(v.lastAt, now.minute) : ''}</td>
              </tr>
              {#if isOpen}
                {@const br = boardRow(v.candidateId)}
                {@const facts = factsOf(g.views)}
                <tr class="more">
                  <td colspan={COLS}>
                    <div class="exp-body">
                      {#if g.views.length > 1}
                        <table class="setups" aria-label="{v.name} 셋업 {g.views.length}개">
                          <thead>
                            <tr><th>셋업</th><th>등급</th><th>상태</th><th class="num">진입</th><th class="num">무효</th><th class="num">손절</th><th class="num">진입까지</th><th>막힌 이유</th></tr>
                          </thead>
                          <tbody>
                            {#each g.views as s, i (s.key)}
                              {@const sg = s.candidateId ? gateCell(gates.data, gates.error, s.candidateId, (at) => kstStamp(at, now.minute)) : null}
                              <tr class:lead={i === 0}>
                                <td data-k="셋업" class:none={!s.setup.text} use:tip={s.setup.tip}>{s.setup.text}{#if s.setup.sub}<span class="sub">{s.setup.sub}</span>{/if}</td>
                                <td data-k="등급" class="grade" class:none={!s.grade.text || s.grade.text === '—'} use:tip={s.grade.tip}>{s.grade.text}</td>
                                <td data-k="상태" class:none={!s.state.text}>
                                  {#if s.candidateId && s.state.text}
                                    <button type="button" class="state link" class:on={s.state.code !== null} onclick={(e) => openRunner(e, s.candidateId)} use:tip={s.state.tip ?? '후보 기록'}>{s.state.text}</button>
                                  {:else}
                                    <span class="state" use:tip={s.state.tip}>{s.state.text}</span>
                                  {/if}
                                </td>
                                <td data-k="진입" class="num tnum" class:none={!s.e.text} class:diff={s.e.differs} use:tip={s.e.tip}>{s.e.text}</td>
                                <td data-k="무효" class="num tnum" class:none={!s.x.text} class:diff={s.x.differs} use:tip={s.x.tip}>{s.x.text}</td>
                                <td data-k="손절" class="num tnum" class:none={!s.h.text} class:diff={s.h.differs} use:tip={s.h.tip}>{s.h.text}</td>
                                <td data-k="진입까지" class="num tnum dist" class:none={!s.dist.text} use:tip={s.dist.tip}>{s.dist.text}</td>
                                <td data-k="막힌 이유" class="gate" class:none={!sg || sg.text === '—' || !sg.text} class:muted={sg?.tone === 'muted'} use:tip={sg?.tip ?? null}>{sg && sg.text !== '—' ? sg.text : ''}</td>
                              </tr>
                            {/each}
                          </tbody>
                        </table>
                      {/if}
                      {#if br}
                        <ScenarioBoard row={br} />
                      {:else if v.candidateId && !board && !boardError}
                        <SkLines lines={1} />
                      {:else if v.candidateId && boardError && !board}
                        <p class="blank">가격 사다리를 읽지 못함 — {describeError(boardError)}</p>
                      {/if}
                      {#if v.detail.length}
                        <dl class="detail">
                          {#each v.detail as d (d.label)}<div><dt>{d.label}</dt><dd use:tip={d.tip}>{d.text}</dd></div>{/each}
                        </dl>
                      {/if}
                      {#if facts.length}
                        <ol class="feed" aria-label="{v.name} 러너 사실">
                          {#each facts as f, i (`${f.kind}-${f.at}-${i}`)}
                            <li>
                              <span class="t tnum" use:tip={kstStamp(f.at, now.minute)}>{kstHm(f.at, now.minute)}</span>
                              <span class="what">
                                {#if f.kind === 'CANDIDATE'}
                                  <Term domain="candidateState" code={f.state} />{#if f.entry_state} · {say('entryState', f.entry_state, f.entry_state)}{/if}{#if f.terminal_reason} · <Term domain="terminal" code={f.terminal_reason} />{/if}
                                {:else if f.kind === 'NO_TRADE'}
                                  미진입 {#each f.reasons as reason, j (reason)}{j > 0 ? ' · ' : ''}<Term domain="noTrade" code={reason} />{/each}
                                {:else}
                                  <Term domain="side" code={f.side} /> {decimalText(f.qty)}주 {decimalText(f.price)} · 수수료 {decimalText(f.fee)}
                                {/if}
                              </span>
                            </li>
                          {/each}
                        </ol>
                      {/if}
                      {#if v.candidateId}<button type="button" class="link drawer" onclick={(e) => openRunner(e, v.candidateId)}>후보 기록 전부 →</button>{/if}
                    </div>
                  </td>
                </tr>
              {/if}
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
    {#if droppedNames.length && viewport.narrow}
      <!-- 폰: 빠진 종목 = 한 행 → 시트(이름 · 빠진 시각 · 어느 목록, 서버 사유는 툴팁). -->
      <PhoneRow title="오늘 목록에서 빠짐" line="워치 · 후보에서 빠진 종목" value="{droppedNames.length}종목" onopen={() => (goneOpen = true)} />
    {:else if droppedNames.length}
      <!-- 오늘 워치 · 후보 목록에서 빠진 종목 — 한 종목 한 번, 접어 둔다(빠진 시각 · 서버 사유는 툴팁). -->
      <details class="gone-fold">
        <summary>오늘 목록에서 빠짐 <span class="tnum">{droppedNames.length}</span>종목</summary>
        <ul class="gone-list">
          {#each droppedNames as m (m.candidate_id)}
            <li use:tip={`${kstStamp(m.at, now.minute)} ${m.from_list === 'WATCH' ? '워치' : '후보'}에서 빠짐 — ${m.reason}`}>{m.name ?? m.symbol ?? m.instrument_id}</li>
          {/each}
        </ul>
      </details>
    {/if}
  {/if}
</Section>

{#if viewport.narrow}
  <!-- 폰 종목 시트 — 줄의 칸 전부 + 데스크 줄 펼침과 같은 내용(다른 셋업 · 가격 사다리 · 세부 · 러너 기록 · 후보 기록). -->
  <Sheet open={sheetOpen && sheetGroup !== null} onclose={() => (sheetOpen = false)} label="{sheetGroup?.views[0].name ?? '종목'} 셋업">
    {#snippet head()}
      {#if sheetGroup}
        {@const v = sheetGroup.views[0]}
        <div class="sh-head">
          <span class="sh-t">{v.name}</span>
          {#if v.code}<span class="sh-a tnum">{v.code}</span>{/if}
          {#if v.dist.text}<span class="sh-v tnum">{v.dist.text}<span class="sh-n">진입까지</span></span>{/if}
        </div>
      {/if}
    {/snippet}
    {#if sheetGroup}
      {@const g = sheetGroup}
      {@const v = g.views[0]}
      {@const br = boardRow(v.candidateId)}
      {@const facts = factsOf(g.views)}
      <div class="psheet">
        <FactList facts={phoneFacts(v, gateOf(v.candidateId), stampOf)} label="{v.name} 셋업" />
        {#if br}
          <h4 class="ps-h">가격 사다리</h4>
          <ScenarioBoard row={br} />
        {:else if v.candidateId && !board && !boardError}
          <SkLines lines={1} />
        {:else if v.candidateId && boardError && !board}
          <p class="blank">가격 사다리를 읽지 못함 — {describeError(boardError)}</p>
        {/if}
        {#each g.views.slice(1) as s (s.key)}
          <h4 class="ps-h">{s.setup.text || '다른 셋업'}{#if s.setup.sub}<span class="ps-sub">{s.setup.sub}</span>{/if}</h4>
          <FactList facts={phoneFacts(s, gateOf(s.candidateId), stampOf)} label="{v.name} {s.setup.text}" />
          {#if s.candidateId}<button type="button" class="ps-btn" onclick={() => sheetRunner(s.candidateId)}>이 셋업의 후보 기록 →</button>{/if}
        {/each}
        {#if facts.length}
          <h4 class="ps-h">러너 기록</h4>
          <ol class="feed" aria-label="{v.name} 러너 사실">
            {#each facts as f, i (`${f.kind}-${f.at}-${i}`)}
              <li>
                <span class="t tnum" use:tip={kstStamp(f.at, now.minute)}>{kstHm(f.at, now.minute)}</span>
                <span class="what">
                  {#if f.kind === 'CANDIDATE'}
                    <Term domain="candidateState" code={f.state} />{#if f.entry_state} · {say('entryState', f.entry_state, f.entry_state)}{/if}{#if f.terminal_reason} · <Term domain="terminal" code={f.terminal_reason} />{/if}
                  {:else if f.kind === 'NO_TRADE'}
                    미진입 {#each f.reasons as reason, j (reason)}{j > 0 ? ' · ' : ''}<Term domain="noTrade" code={reason} />{/each}
                  {:else}
                    <Term domain="side" code={f.side} /> {decimalText(f.qty)}주 {decimalText(f.price)} · 수수료 {decimalText(f.fee)}
                  {/if}
                </span>
              </li>
            {/each}
          </ol>
        {/if}
        <div class="ps-acts">
          {#if v.state.code === 'ACTIVE'}<a class="ps-btn" href={router.href(portfolioPath('paper'))}>보유 — 포트폴리오에서 보기 →</a>{/if}
          {#if v.href}<a class="ps-btn" href={router.href(v.href)} onclick={(e) => focusRow(e, v.key)}>차트에서 보기 →</a>{/if}
          {#if v.candidateId}<button type="button" class="ps-btn" onclick={() => sheetRunner(v.candidateId)}>후보 기록 전부 →</button>{/if}
        </div>
      </div>
    {/if}
  </Sheet>

  <!-- 폰 거르기 시트 — 거름 넷(서버가 건다) + 셋업 표 요약(원형 · 버킷 · 러너 건수). -->
  <Sheet open={filterOpen} onclose={() => (filterOpen = false)} label="거르기">
    {#snippet head()}<div class="sh-head"><span class="sh-t">거르기</span></div>{/snippet}
    <div class="psheet pfilters">
      {#each FILTERS as f (f.key)}{@render pick(f)}{/each}
      {#if active}<button type="button" class="ps-btn" onclick={() => (filters = { ...NO_FILTERS })}>거름 모두 풀기</button>{/if}
      {#if summary}
        <h4 class="ps-h">셋업 표 요약</h4>
        {#each summary.split(' / ') as s (s)}<p class="ps-sum">{s}</p>{/each}
      {/if}
    </div>
  </Sheet>

  <!-- 폰 빠진 종목 시트 — 이름 | 빠진 시각 · 어느 목록(서버 사유는 줄 툴팁). -->
  <Sheet open={goneOpen && droppedNames.length > 0} onclose={() => (goneOpen = false)} label="오늘 목록에서 빠진 종목">
    {#snippet head()}<div class="sh-head"><span class="sh-t">오늘 목록에서 빠짐</span><span class="sh-a tnum">{droppedNames.length}종목</span></div>{/snippet}
    <div class="psheet">
      <FactList facts={droppedNames.map((m) => ({ label: m.name ?? m.symbol ?? m.instrument_id, value: `${kstHm(m.at, now.minute)} ${m.from_list === 'WATCH' ? '워치' : '후보'}에서 빠짐`, hint: `${kstStamp(m.at, now.minute)} — ${m.reason}` }))} label="빠진 종목" />
    </div>
  </Sheet>
{/if}

<style>
  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 16px;
    margin-bottom: 8px;
  }

  .pick {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--fs-13);
  }

  .k {
    color: var(--ink3);
  }

  select {
    max-width: 22em;
    font: inherit;
    color: var(--ink);
    background: transparent;
    border: 0;
    border-bottom: 1px solid var(--line2);
    padding: 2px 0;
  }

  /* 칩 — 박스 없이 글자 위계와 밑줄만(무채색). 고른 칩 = 진한 글자 + 밑줄. 보유 칩은 포트폴리오로 가는 링크. */
  .chips {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 18px;
    margin-bottom: 10px;
  }

  .chip {
    padding: 4px 0;
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink3);
    background: none;
    border: 0;
    border-bottom: 1px solid transparent;
    cursor: pointer;
    white-space: nowrap;
    text-decoration: none;
    transition:
      color var(--dur-hover) var(--ease),
      border-color var(--dur-tab) var(--ease);
  }

  .chip:hover:not(:disabled) {
    color: var(--ink2);
  }

  .chip[aria-pressed='true'] {
    color: var(--ink);
    border-bottom-color: var(--ink);
  }

  .chip.held {
    margin-left: auto;
    color: var(--ink2);
  }

  .chip:disabled {
    cursor: default;
  }

  .chip:focus-visible {
    outline: 2px solid var(--accent);
  }

  .summary {
    margin-bottom: 10px;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .blank {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .blank.fail {
    margin-bottom: 8px;
    color: var(--ink2);
  }

  /* 오늘 목록에서 빠진 종목 — 접힘, 이름만 쉼표 없이 흐르는 줄. */
  .gone-fold {
    margin-top: 10px;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .gone-fold > summary {
    cursor: pointer;
    color: var(--ink2);
  }

  .gone-list {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 14px;
    margin: 6px 0 0;
    padding: 0;
    list-style: none;
  }

  .scroll {
    overflow-x: auto;
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-14);
  }

  th {
    padding: 6px 10px 6px 0;
    text-align: left;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    border-bottom: 1px solid var(--line);
    white-space: nowrap;
  }

  td {
    padding: 7px 10px 7px 0;
    vertical-align: top;
    border-bottom: 1px solid var(--line);
    overflow-wrap: anywhere;
  }

  tr.row.on td {
    border-bottom-color: transparent;
    background: var(--s1);
  }

  tr.more td {
    padding: 4px 10px 12px 24px;
    background: var(--s1);
  }

  .num {
    text-align: right;
  }

  .ex {
    width: 22px;
    padding-right: 4px;
  }

  .exp {
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    color: var(--ink3);
    border-radius: 50%;
  }

  .exp svg {
    transition: transform var(--dur-hover) var(--ease);
  }

  .exp[aria-expanded='true'] svg {
    transform: rotate(90deg);
  }

  .exp:hover {
    color: var(--ink);
  }

  .nm {
    color: var(--ink);
  }

  .code {
    display: block;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .grade {
    font-weight: 600;
  }

  .setup {
    display: block;
    color: var(--ink);
  }

  /* 같은 종목의 다른 셋업 수 — 누르면 줄 펼침(셋업 목록). 박스 없이 작은 밑줄 글자. */
  .more-setups {
    display: block;
    margin-top: 2px;
    padding: 0;
    font: inherit;
    font-size: var(--fs-12);
    color: var(--ink3);
    background: none;
    border: 0;
    cursor: pointer;
    text-decoration: underline;
    text-decoration-color: var(--line2);
    text-underline-offset: 3px;
  }

  .more-setups:hover {
    color: var(--ink);
  }

  /* 펼침 안 셋업 목록 — 대표 셋업(줄의 칸) 줄을 굵게. */
  .setups {
    width: auto;
    font-size: var(--fs-13);
  }

  table.setups th,
  table.setups td {
    padding: 4px 16px 4px 0;
    background: transparent;
  }

  .setups tr.lead td:first-child {
    font-weight: 600;
  }

  .sub {
    display: block;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .state {
    color: var(--ink3);
    white-space: nowrap;
  }

  .state.on {
    color: var(--ink);
  }

  a.state {
    text-decoration: none;
  }

  .e {
    color: var(--ink);
  }

  /* 러너 값이 검색식과 다른 칸 — 색이 아니라 굵기. */
  .diff {
    font-weight: 600;
  }

  .stale {
    color: var(--ink3);
  }

  .dist {
    color: var(--ink2);
  }

  .gate {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .gate.muted {
    color: var(--ink3);
  }

  .when {
    font-size: var(--fs-12);
    color: var(--ink3);
    white-space: nowrap;
  }

  .link {
    padding: 0;
    font: inherit;
    color: var(--ink2);
    background: none;
    border: 0;
    cursor: pointer;
    text-align: left;
  }

  .link:hover {
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .link.state.on {
    color: var(--ink);
  }

  .exp-body {
    display: grid;
    gap: 8px;
    max-width: 1100px;
  }

  .detail {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 20px;
    margin: 0;
    font-size: var(--fs-13);
  }

  .detail div {
    display: flex;
    gap: 6px;
  }

  .detail dt {
    color: var(--ink3);
  }

  .detail dd {
    margin: 0;
    color: var(--ink2);
  }

  .feed {
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-13);
  }

  .feed li {
    display: grid;
    grid-template-columns: 6em minmax(0, 1fr);
    gap: 8px;
    padding: 2px 0;
  }

  .feed .t {
    color: var(--ink3);
  }

  .feed .what {
    color: var(--ink2);
  }

  .drawer {
    justify-self: start;
    font-size: var(--fs-12);
  }

  .mono {
    font-family: var(--f-mono);
  }

  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }

  /* 폰 — 칩 한 줄(누르기 44px) + [거르기], 표 대신 묶음 머리(PhoneHead) + 한 종목 한 행(PhoneRow) + [더 보기](PhoneMore) · 시트.
     표 · 거름 줄은 폰에서 그리지 않는다(마크업 분기). */
  @media (max-width: 760px) {
    .chips {
      flex-wrap: nowrap;
      align-items: center;
      gap: 0 18px;
      overflow-x: auto;
      scrollbar-width: none;
      margin-bottom: 4px;
    }

    .chip {
      display: inline-flex;
      align-items: center;
      gap: 4px;
      min-height: 44px;
      padding: 0;
      font-size: var(--fs-15);
    }

    .chip.held {
      margin-left: 0;
    }

    .chip.filt {
      margin-left: auto;
      color: var(--ink2);
    }

    .chip.filt[aria-pressed='true'] {
      color: var(--ink);
      border-bottom-color: transparent;
      font-weight: 600;
    }

    .plist {
      margin: 0;
      padding: 0;
      list-style: none;
    }

    .sh-head {
      display: flex;
      align-items: baseline;
      gap: 8px;
      width: 100%;
      min-width: 0;
    }

    .sh-t {
      min-width: 0;
      font-size: 19px;
      font-weight: 600;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .sh-a {
      flex: none;
      font-size: 13px;
      color: var(--ink3);
    }

    .sh-v {
      display: inline-flex;
      align-items: baseline;
      gap: 6px;
      margin-left: auto;
      font-size: 19px;
      font-weight: 600;
      white-space: nowrap;
    }

    .sh-n {
      font-size: 13px;
      font-weight: 400;
      color: var(--ink3);
    }

    .psheet {
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 4px;
      padding: 0 16px 20px;
    }

    .ps-h {
      margin: 16px 0 4px;
      font-size: var(--fs-16);
      font-weight: 600;
      color: var(--ink);
    }

    .ps-sub {
      margin-left: 8px;
      font-size: 13px;
      font-weight: 400;
      color: var(--ink3);
    }

    .ps-acts {
      display: grid;
      gap: 0;
      margin-top: 12px;
    }

    .ps-btn {
      display: flex;
      align-items: center;
      min-height: 48px;
      padding: 0;
      font-size: var(--fs-15);
      color: var(--ink);
      text-align: left;
      text-decoration: none;
      background: none;
      border: 0;
      border-top: 1px solid var(--line);
      cursor: pointer;
    }

    .ps-sum {
      margin: 0;
      padding: 8px 0;
      font-size: 14px;
      color: var(--ink2);
      border-top: 1px solid var(--line);
      overflow-wrap: anywhere;
    }

    .feed {
      font-size: 14px;
    }

    .feed li {
      grid-template-columns: 4em minmax(0, 1fr);
      padding: 6px 0;
      border-top: 1px solid var(--line);
    }

    /* 거르기 시트 — 거름 하나 = 이름 위 · 고르기 아래(16px — iOS 확대 방지, 44px 누르기). */
    .pfilters .pick {
      display: grid;
      gap: 2px;
      padding: 10px 0;
      font-size: 14px;
      border-top: 1px solid var(--line);
    }

    .pfilters select {
      width: 100%;
      max-width: none;
      min-height: 44px;
      font-size: 16px;
    }
  }
</style>
