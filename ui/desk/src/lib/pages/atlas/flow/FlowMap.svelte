<script lang="ts">
  /**
   * 지도·자료실 > 시장 지도 = **흐름 지도**(plan/UI.md §5.7.1 · 2026-10-08 대표님 "지금의 지도 섹터맵을 이거로 대체").
   * 시장 → 섹터 → 분야 → 종목을 내려가며 단계마다 "부모보다 강한가"를 본다. x = 긴 창(60세션) 부모 대비, y = 짧은 창(20세션) 부모 대비,
   * 원 넓이 = 시총, 색 = 고른 창 부모 대비 부호(회전 보기는 그 세션 서버 사분면 — 대표님 2026-10-10). 모든 값은 `ui.sector_graph.v1`(관계망과 같은 주제)의 서버 값 — 화면은 고르고 놓을 뿐이다.
   * 기본 축 = 상대 추세 회전(§21.3 `ui.rs_rotation.v1`, 단계 들어갈 때 한 번 요청): x = 상대 추세 · y = 추세 변화(100 기준), 꼬리·재생·체류 일수·
   * 부모 지수 배경은 그 배열 그대로. 회전 값을 못 받거나 NOT_READY 면 창 차이(60·20세션 부모 대비) 보기로 돌아가고 사유를 적는다 — 빈 지도는 없다(4f 2026-10-08).
   * 묶음 가중이 표시 전용(FIXED_ASOF_CAP)이면 그 표지를 지도에 보인다. 5세션 창은 서버가 실으면 창 선택에 그대로.
   * 셋째 축 = 분기 펀드 포지셔닝(plan/UI.md §26.4, `ui.nport_sector_flow.v1` — 시장 단계만): x = 직전 분기 대비 비중 변화 %p, y = 가격 효과 뺀
   * 순매수 ÷ 직전 분기 섹터 가치 %, 원 넓이 = 그 분기 섹터 보유 가치, 색 = 비중 변화 부호, 꼬리 · 재생 = 분기. 섹터 안 · 못 받음 · 국장 =
   * 창 차이로 그리고 사유 한 줄. 사분면은 두 부호를 말로 옮길 뿐(판정 이름 없음).
   * 옛 시장 지도의 구획은 §5.7.1 표대로 모두 옮겼다(요약 수치·출처·검색·선택 종목 패널·연결 기준·형식 결함·러너 원천).
   * 2026-10-21(정민님 "흐름·회전 탭이 왜 또 있지"): 브리핑 › 시장 지도의 흐름 보기 하나로. 표시 전환 = [회전 산점도 · 일별 히트맵 · 분기 펀드]
   * (일별 히트맵 = `RotationHeatmap`, 섹터 · 분야 단계만). 안쪽 탭 둘은 지웠다 — 공급·경쟁 관계 = 종목 원 누름 · 아래 상세의 [관계망에서 보기](2026-11-03 지도 안 관계망, MapTab),
   * 여러 섹터에 걸친 종목 = 순위 목록의 '걸친 섹터' 열 · 거르개.
   */
  import { NO_REASON, reasonText } from '../../../blank';
  import { demandTopics, desk, requestRotation } from '../../../data/client.svelte';
  import { dayChanges } from '../dayChange';
  import type { AtlasMarket, MarketMapData, SectorGraphData } from '../../../data/atlas';
  import type { RotationData, RotationRequest } from '../../../data/atlasRotation';
  import { fundPositioning } from '../../../data/fundPositioning.svelte';
  import { exactValue } from '../../../data/nport';
  import { measuredWhy, missingWhy, nsStamp, usdText } from '../../analysis/nportView';
  import { describeError, type AtlasTopicId, type RotationOutcome } from '../../../data/protocol';
  import { reducedMotion } from '../../../shell/motion';
  import { kstStamp } from '../../../format';
  import { say } from '../../../glossary';
  import { mapFocusPath } from '../../../nav';
  import { now } from '../../../now.svelte';
  import { router } from '../../../router.svelte';
  import Sheet from '../../../shell/Sheet.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import FactList, { type Fact } from '../../../widgets/FactList.svelte';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import Segmented from '../../../widgets/Segmented.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import ErrorState from '../../../widgets/state/ErrorState.svelte';
  import { pctText } from '../graph';
  import { viewport } from '../../../shell/viewport.svelte';
  import RunnerSectors from '../RunnerSectors.svelte';
  import { atlasSelection } from '../selection.svelte';
  import { mcapText } from '../view';
  import Detail from './Detail.svelte';
  import FlowCanvas from './FlowCanvas.svelte';
  import Ladder from './Ladder.svelte';
  import {
    attachFund,
    attachRotation,
    axisWindows,
    axisWords,
    coordBlank,
    coords,
    coordText,
    quadrantAt,
    streakAt,
    type Axes,
    decomposition,
    findRows,
    levelView,
    pathOfName,
    pathOfRow,
    quadrantWords,
    ROOT,
    shareText,
    sortItems,
    summarize,
    validPath,
    valueAt,
    windowsOf,
    type FlowItem,
    type FlowPath,
    type FundSeries,
  } from './model';
  import RotationHeatmap from '../rotation/RotationHeatmap.svelte';
  import { mapFocus, type Mark } from '../focus/morph';
  import { untrack, type Snippet } from 'svelte';
  import { DRAW_LIMIT, sceneOf, type SceneBuild } from './scene';
  import { flowState, type FlowBasis } from './state.svelte';

  const MARKETS = [
    { id: 'KR', label: '국장' },
    { id: 'US', label: '미장' },
  ] as const;
  const WORD: Record<AtlasMarket, string> = { KR: '국장', US: '미장' };
  const KIND_WORD = { MARKET: '섹터', SECTOR: '분야', FIELD: '종목' } as const;

  let { controls }: { controls?: Snippet } = $props();

  const market = $derived(atlasSelection.market);
  const graphTopic = $derived<AtlasTopicId>(market === 'KR' ? 'atlasGraphKr' : 'atlasGraphUs');
  const mapTopic = $derived<AtlasTopicId>(market === 'KR' ? 'atlasMapKr' : 'atlasMapUs');
  const intradayTopic = $derived<AtlasTopicId>(market === 'KR' ? 'atlasIntradayKr' : 'atlasIntradayUs');
  $effect(() => demandTopics('atlas-flow', [graphTopic, mapTopic, intradayTopic]));
  const gState = $derived(market === 'KR' ? desk.atlasGraphKr : desk.atlasGraphUs);
  const mState = $derived(market === 'KR' ? desk.atlasMapKr : desk.atlasMapUs);
  const doc = $derived<SectorGraphData | null>(gState.env?.data ?? null);
  const map = $derived<MarketMapData | null>(mState.env?.data ?? null);
  /** 종목 등락(장중 스윕 LIVE = 오늘 · 아니면 지난 세션 종가, 한 갈래만 — dayChange.ts). 순위표 종목 행의 작은 줄에. */
  const changes = $derived(map ? dayChanges(map, (market === 'KR' ? desk.atlasIntradayKr : desk.atlasIntradayUs).env?.data ?? null) : null);

  // 주소로 온 자리(/brief/map/:market(/:이름)?view=flow — 브리핑 섹터 구역·섹터 퀵, §5.7.2 · 옛 /brief/flow · /atlas/map/:market) → 한 번 맡긴다.
  let lastEntry = '';
  $effect(() => {
    const r = router.route;
    if (r.kind !== 'page' || r.page !== 'brief' || r.tab !== 'map' || (r.market !== 'KR' && r.market !== 'US')) return;
    const k = `${r.market}|${r.symbol ?? ''}`;
    if (k === lastEntry) return;
    lastEntry = k;
    flowState.open(r.market, r.symbol, null);
  });

  // 다른 화면이 맡긴 자리 — 시장부터 맞추고, 문서가 오면 이름이 같은 단계를 연다.
  let note = $state<string | null>(null);
  $effect(() => {
    const req = flowState.request;
    if (!req) return;
    if (req.market && req.market !== atlasSelection.market) {
      atlasSelection.market = req.market;
      return;
    }
    if (!doc || doc.market !== atlasSelection.market) return;
    flowState.request = null;
    note = null;
    if (req.code) {
      const i = doc.rows.findIndex((r) => r.code === req.code);
      if (i >= 0) {
        go(pathOfRow(doc, i), `I:${req.code}`, 'none');
        return;
      }
    }
    if (req.name) {
      const p = pathOfName(doc, req.name);
      if (p) {
        go(p, null, 'none');
        return;
      }
      note = `브리핑의 '${req.name}' 과 이름이 같은 분야·섹터가 이 지도 분류에 없어 시장 단계로 열었다`;
    }
    go(ROOT, null, 'none');
  });

  const path = $derived<FlowPath>(doc ? validPath(doc, flowState.path) : ROOT);
  /** 일별 히트맵은 섹터 · 분야 행만 있다 — 종목 단계(분야 안)에서는 회전 산점도로 그린다. */
  const heatOk = $derived(path.field === null);
  const useHeat = $derived(flowState.basis === 'heatmap' && heatOk);
  /** 산점도가 쓰는 축(히트맵을 골랐지만 종목 단계면 회전). */
  const scatter = $derived<'rotation' | 'fund'>(flowState.basis === 'fund' ? 'fund' : 'rotation');
  const axesW = $derived(doc ? axisWindows(doc) : { long: 60, short: 20 });
  const windows = $derived(doc ? windowsOf(doc) : [20, 60]);
  const win = $derived(windows.includes(flowState.window) ? flowState.window : axesW.short);
  const viewW = $derived(doc ? levelView(doc, path) : null);

  // ── 상대 추세 회전(§21.3) — 단계마다 한 번 요청, 기준일이 바뀌면 다시 ──
  const rotReq = $derived.by((): RotationRequest | null => {
    if (!doc) return null;
    const parent: RotationRequest['parent'] =
      path.field !== null && doc.fields[path.field] ? { kind: 'FIELD', id: doc.fields[path.field].id } : path.sector !== null ? { kind: 'SECTOR', id: path.sector } : { kind: 'MARKET' };
    return { market: doc.market, parent, limit: DRAW_LIMIT };
  });
  const rotKey = $derived(rotReq && doc ? `${rotReq.market}|${doc.as_of ?? ''}|${rotReq.parent.kind}:${'id' in rotReq.parent ? rotReq.parent.id : ''}` : null);
  let rotCache = $state<Record<string, RotationOutcome | 'pending'>>({});
  $effect(() => {
    if (scatter !== 'rotation' || useHeat || !rotReq || !rotKey || rotCache[rotKey]) return;
    const key = rotKey;
    rotCache = { ...rotCache, [key]: 'pending' };
    void requestRotation(rotReq).then((o) => (rotCache = { ...rotCache, [key]: o }));
  });
  const rotOutcome = $derived(rotKey ? rotCache[rotKey] : undefined);
  const rotPending = $derived(scatter === 'rotation' && !useHeat && (rotOutcome === undefined || rotOutcome === 'pending'));
  const rot = $derived<RotationData | null>(rotOutcome && rotOutcome !== 'pending' && rotOutcome.kind === 'ready' && rotOutcome.env.data.status === 'READY' ? rotOutcome.env.data : null);
  /** 칸 값이 null 일 때 — 문서가 준비 안 됐으면 그 사유·상태, 준비됐으면 서버 blank_reason(없으면 사유 없음). */
  const docReason = (d: SectorGraphData) => reasonText(d.status === 'READY' ? null : d.blank_reason, d.status === 'READY' ? null : d.status);
  const rotReason = (r: RotationData) => reasonText(r.blank_reason, null);
  /** 이 화면에서 회전 문서를 한 번이라도 받았는지 — 첫 도착 전에는 순위를 창 기준으로 먼저 줄 세웠다 다시 섞지 않는다(2026-10-11 레이아웃 이동). */
  let rotSeen = $state(false);
  $effect(() => {
    if (rot) rotSeen = true;
  });
  /** 회전을 보이지 못한 사유(창 보기로 돌아감). */
  const rotFail = $derived.by((): string | null => {
    if (scatter !== 'rotation' || !rotOutcome || rotOutcome === 'pending') return null;
    if (rotOutcome.kind === 'error') return describeError(rotOutcome.error);
    return rotOutcome.env.data.status === 'READY' ? null : (rotOutcome.env.data.blank_reason ?? '회전 문서가 NOT_READY');
  });
  const useRot = $derived(scatter === 'rotation' && rot !== null);

  // ── 분기 펀드 포지셔닝(§26.4) — 시장 단계(섹터)만, 축을 고를 때 한 번(시장마다 한 벌 — 섹터 상세 · 브리핑 모달과 나눠 씀). 국장은 생산 전. ──
  $effect(() => {
    if (flowState.basis === 'fund' && market === 'US') fundPositioning.need('US');
  });
  const fundSlot = $derived(market === 'US' ? fundPositioning.slot('US') : null);
  const fundData = $derived(fundSlot?.env?.data ?? null);
  const fundAtRoot = $derived(path.sector === null);
  const useFund = $derived(flowState.basis === 'fund' && market === 'US' && fundAtRoot && fundData !== null && fundData.missing === null && fundData.quarters.length > 0);
  const fundPending = $derived(flowState.basis === 'fund' && market === 'US' && fundAtRoot && fundData === null && !fundSlot?.error);
  /** 펀드 포지셔닝을 보이지 못한 사유(창 차이로 그린다). */
  const fundFail = $derived.by((): string | null => {
    if (flowState.basis !== 'fund') return null;
    if (market !== 'US') return '국장 분기 펀드 포지셔닝 — ETF 보유의 섹터 노출 · 투자자별 순매수 섹터 합 생산 전';
    if (!fundAtRoot) return '분기 펀드 포지셔닝은 섹터 단계만(분기 보고 합)';
    if (fundSlot?.error && !fundData) return `분기 펀드 포지셔닝을 받지 못함 — ${describeError(fundSlot.error)}`;
    if (fundData?.missing) return missingWhy(fundData.missing)?.text ?? '분기 펀드 포지셔닝 없음';
    if (fundData && fundData.quarters.length === 0) return '분기 펀드 포지셔닝 표가 비어 있음';
    return null;
  });
  /** 섹터마다 서버 점을 축 단위로만 옮긴 계열(0–1 → %p · %). */
  const fundSeries = $derived.by(() => {
    const m = new Map<string, FundSeries>();
    if (!fundData) return m;
    for (const s of fundData.sectors) {
      m.set(s.sector, {
        x: s.points.map((p) => (p.share_change.value === null ? null : p.share_change.value * 100)),
        y: s.points.map((p) => (p.flow_pct.value === null ? null : p.flow_pct.value * 100)),
        value: s.points.map((p) => exactValue(p.value_usd)),
        xWhy: s.points.map((p) => measuredWhy(p.share_change)?.text ?? null),
        yWhy: s.points.map((p) => measuredWhy(p.flow_pct)?.text ?? null),
      });
    }
    return m;
  });
  const fundTailOptions = [
    { id: '0', label: '없음' },
    { id: '1', label: '1분기' },
    { id: '2', label: '2분기' },
    { id: '4', label: '4분기' },
  ];

  const last = $derived(useFund && fundData ? fundData.quarters.length - 1 : rot ? rot.axis.length - 1 : 0);
  /** 재생 중 소수 시점(그림) · 그 반올림(목록·요약·말풍선 — 세션이 바뀔 때만 다시 그린다). */
  const tDraw = $derived(Math.max(0, Math.min(last, flowState.t ?? last)));
  const tInt = $derived(Math.round(tDraw));
  const fundQuarters = $derived(fundData ? fundData.quarters.map((q) => q.quarter) : []);
  const axes = $derived<Axes>(useFund ? { ...axesW, fund: { t: tInt, quarters: fundQuarters } } : useRot && rot ? { ...axesW, rot: { t: tInt, dates: rot.axis } } : axesW);
  const axesDraw = $derived<Axes>(useFund ? { ...axesW, fund: { t: tDraw, quarters: fundQuarters } } : useRot && rot ? { ...axesW, rot: { t: tDraw, dates: rot.axis } } : axesW);
  const view = $derived(viewW && doc && useFund ? attachFund(viewW, fundSeries) : viewW && doc && useRot && rot ? attachRotation(viewW, doc, rot) : viewW);
  /** 지금 분기(펀드 포지셔닝 보기). */
  const fundQ = $derived(useFund && fundData ? (fundData.quarters[tInt] ?? null) : null);

  // 재생 — 공개 구간을 초당 12세션으로(모션 줄이기면 단추 대신 끌기만).
  let playing = $state(false);
  let raf = 0;
  function stopPlay(): void {
    playing = false;
    cancelAnimationFrame(raf);
    raf = 0;
    if (flowState.t !== null) flowState.t = Math.round(flowState.t);
  }
  function togglePlay(): void {
    if (playing) {
      stopPlay();
      return;
    }
    if (tInt >= last) flowState.t = 0;
    playing = true;
    let prev = 0;
    const step = (now: number) => {
      const dt = prev ? Math.min(0.05, (now - prev) / 1000) : 0;
      prev = now;
      // 회전 = 초당 12세션, 펀드 포지셔닝 = 초당 1.5분기(분기 몇 개뿐).
      const next = (flowState.t ?? last) + dt * (useFund ? 1.5 : 12);
      if (next >= last) {
        flowState.t = null;
        stopPlay();
        return;
      }
      flowState.t = next;
      raf = requestAnimationFrame(step);
    };
    raf = requestAnimationFrame(step);
  }
  $effect(() => () => cancelAnimationFrame(raf));
  const tailOptions = [
    { id: '0', label: '없음' },
    { id: '10', label: '2주' },
    { id: '20', label: '4주' },
    { id: '40', label: '8주' },
  ];
  /** 시간 축 배경 = 부모 지수(서버 `parent_level`) — 끌기 막대 뒤 선. */
  const parentLine = $derived.by(() => {
    if (!rot) return null;
    const vs = rot.parent_level;
    const ok = vs.filter((v): v is number => v !== null);
    if (ok.length < 2) return null;
    const lo = Math.min(...ok);
    const hi = Math.max(...ok);
    const span = hi - lo || 1;
    let d = '';
    let pen = false;
    vs.forEach((v, i) => {
      if (v === null) {
        pen = false;
        return;
      }
      const x = (i / Math.max(1, vs.length - 1)) * 100;
      const y = 26 - ((v - lo) / span) * 22;
      d += `${pen ? 'L' : 'M'}${x.toFixed(2)} ${y.toFixed(2)}`;
      pen = true;
    });
    return { d, lo, hi };
  });

  // 봇이 지금 다루는 종목(열린 후보·보유) — 시장 지도 `bot_states` 그대로. 배포 유니버스(거의 전 종목)는 표지에서 뺀다(아래 상세에는 그대로).
  const botCodes = $derived.by(() => {
    const s = new Set<string>();
    if (!map) return s;
    for (const n of map.nodes) {
      if (n.bot === null) continue;
      const b = map.bot_states[n.bot];
      if (b.candidates > 0 || b.held > 0) s.add(n.code);
    }
    return s;
  });

  const build = $derived(view && doc ? sceneOf(view, axesDraw, win, doc.mcap_unit, botCodes, useFund ? flowState.fundTail : useRot ? flowState.tail : 0) : null);
  const sorted = $derived(view ? sortItems(view.items, flowState.sort, axes) : []);
  const order = $derived(sorted.filter((it) => build?.scene.items.some((s) => s.key === it.key)).map((it) => it.key));
  const summary = $derived(view ? summarize(view, axes) : null);

  // 전환 요청 — 단계가 바뀔 때만(seq). 값이 새로 오면 그대로 바꾼다.
  let motion = $state<{ how: 'in' | 'out' | 'morph' | 'none'; key: string | null; seq: number }>({ how: 'in', key: null, seq: 0 });
  function go(next: FlowPath, sel: string | null, how: 'in' | 'out' | 'morph' | 'none', key: string | null = null): void {
    stopPlay();
    flowState.t = null;
    flowState.path = next;
    flowState.sel = sel;
    motion = { how, key, seq: motion.seq + 1 };
  }

  function dive(key: string): void {
    if (!doc || !view) return;
    const it = view.items.find((x) => x.key === key);
    if (!it) return;
    if (it.kind === 'SECTOR') go({ sector: it.id, field: null }, null, 'in', key);
    else if (it.kind === 'FIELD') go({ sector: path.sector, field: it.index }, null, 'in', key);
    else if (it.code) openNetwork(key);
  }

  // ─── 종목 → 관계망(2026-11-03 정민님 "시장지도에서 종목 눌렀을 때 바로 저 화면으로" — 시안 A 이어 붙이기) ───
  // 종목 원 한 번 누름 = 그 종목 관계망(섹터 · 분야 원은 그대로 고름 → 다시 누름 = 안으로). 누른 원의 화면 자리 · 칠을 재어 지도 탭에 넘긴다 —
  // 그 원이 관계망 가운데 노드로 옮겨 간다(focus/morph.ts). 관계망에서 종목분석은 가운데 노드 · [종목분석 →] 한 번.
  let canvasRef = $state<{ mark: (key: string) => Mark | null }>();
  function openNetwork(key: string): void {
    if (!doc || !key.startsWith('I:')) return;
    const code = key.slice(2);
    if (mapFocus.open) mapFocus.open(doc.market, code, canvasRef?.mark(key) ?? null);
    else router.navigate(mapFocusPath(doc.market, code));
  }
  // 관계망에서 돌아올 때 — 가운데 종목이 이 그림에 있으면 그 원의 자리(대역이 내려앉을 곳)를 알려 주고 그 종목을 고른 채로 둔다.
  $effect(() => {
    const locate = (m: AtlasMarket, code: string, selectIt: boolean): Mark | null => {
      if (!doc || doc.market !== m) return null;
      const key = `I:${code}`;
      if (selectIt && view?.items.some((x) => x.key === key)) flowState.sel = key;
      return canvasRef?.mark(key) ?? null;
    };
    mapFocus.locate = locate;
    return () => {
      if (mapFocus.locate === locate) mapFocus.locate = null;
    };
  });

  function up(toRoot = false): void {
    if (!doc) return;
    if (path.field !== null && !toRoot) {
      go({ sector: path.sector, field: null }, `F:${path.field}`, 'out', `F:${path.field}`);
    } else if (path.sector !== null) {
      const key = `S:${path.sector}`;
      go(ROOT, key, 'out', key);
    }
  }

  function crumbTo(level: 'MARKET' | 'SECTOR'): void {
    if (level === 'MARKET') up(true);
    else up(false);
  }

  function select(key: string | null): void {
    flowState.sel = key;
  }

  function setMarket(m: AtlasMarket): void {
    if (m === market) return;
    atlasSelection.market = m;
    go(ROOT, null, 'in');
  }

  // 시장을 바깥(지도 탭 공통 시장 단추)에서 바꿔도 setMarket 과 같이 처음(시장 단계)으로.
  let seenMarket: AtlasMarket | null = null;
  $effect(() => {
    const m = market;
    untrack(() => {
      if (seenMarket !== null && seenMarket !== m) {
        go(ROOT, null, 'in');
      }
      seenMarket = m;
    });
  });

  // Esc = 위로(입력 칸 밖에서).
  function onKey(e: KeyboardEvent): void {
    // 관계망이 열려 있으면 Esc 는 관계망을 닫는다(지도 탭) — 지도 단계는 그대로.
    if (e.key !== 'Escape' || useHeat || mapFocus.active) return;
    const t = e.target as HTMLElement | null;
    if (t?.closest('input, textarea, [role=dialog]')) return;
    if (path.sector === null) return;
    e.preventDefault();
    up();
  }

  // 검색 — 종목 → 그 종목의 분야로 들어가 선택.
  let query = $state('');
  const hits = $derived(doc && query.trim() ? findRows(doc, query, 10) : []);
  function pick(row: number): void {
    if (!doc) return;
    const r = doc.rows[row];
    if (flowState.basis === 'heatmap') flowState.basis = 'rotation';
    go(pathOfRow(doc, row), `I:${r.code}`, 'none');
    query = '';
  }

  // 경로 줄 — 단계마다 부모 대비(서버 조각).
  const crumbs = $derived.by(() => {
    if (!doc) return [];
    const d = decomposition(doc, { sector: path.sector, field: path.field, row: null }, win);
    const out: { level: 'MARKET' | 'SECTOR' | 'FIELD'; name: string; value: number | null; unit: '%' | '%p' }[] = [{ level: 'MARKET', name: `${WORD[doc.market]} 전체`, value: d.rows[0]?.value ?? null, unit: '%' }];
    if (path.sector !== null) out.push({ level: 'SECTOR', name: doc.sectors.find((s) => s.id === path.sector)?.name ?? path.sector, value: d.rows[1]?.value ?? null, unit: '%p' });
    if (path.field !== null) out.push({ level: 'FIELD', name: doc.fields[path.field]?.name ?? '', value: d.rows[2]?.value ?? null, unit: '%p' });
    return out;
  });

  const selItem = $derived(view && flowState.sel ? (view.items.find((x) => x.key === flowState.sel) ?? null) : null);

  // 새 단계의 회전 응답을 기다리는 동안은 앞 장면을 든다(전환이 창 값으로 시작했다가 튀지 않게) — 응답(또는 실패)이 오면 그때 바꾼다.
  let held: { build: SceneBuild; motion: typeof motion } | null = null;
  const display = $derived.by(() => {
    if (!build) return held;
    if ((rotPending || fundPending) && held) return held;
    held = { build, motion };
    return held;
  });

  function tipFor(key: string) {
    if (!view || !doc) return null;
    const it = view.items.find((x) => x.key === key);
    if (!it) return null;
    const { x, y } = coords(it, axes);
    const q = quadrantAt(it, axes);
    const tone = (v: number | null) => (v === null ? 'muted' : v > 0.0049 ? 'up' : v < -0.0049 ? 'down' : '');
    const words = axisWords(axes);
    const lines: [string, string, string?][] = [];
    if (axes.rot) lines.push(['시점', axes.rot.dates[tInt] ?? '', 'muted']);
    if (axes.fund) lines.push(['분기', `${axes.fund.quarters[tInt] ?? ''}${fundQ?.in_progress ? ' · 보고 들어오는 중' : ''}`, 'muted']);
    const rel = axes.rot || axes.fund ? '' : ` ${view.parent.name} 대비`;
    lines.push([`${words.x}${rel}`, coordText(x, axes, 'x') ?? (coordBlank(it, axes, 'x') ?? '값 없음'), tone(x)]);
    lines.push([`${words.y}${rel}`, coordText(y, axes, 'y') ?? (coordBlank(it, axes, 'y') ?? '값 없음'), tone(y)]);
    if (axes.fund && fundData) {
      const pt = fundData.sectors.find((s) => `S:${s.sector}` === key)?.points[tInt] ?? null;
      if (pt) {
        lines.push(['보유 가치', usdText(pt.value_usd)]);
        lines.push(['보유 펀드', `${pt.holders.toLocaleString('ko-KR')}곳 · 패널 ${pt.panel_funds.toLocaleString('ko-KR')}곳`]);
        if (pt.unpriced > 0) lines.push(['값 못 매긴 위치', `${pt.unpriced.toLocaleString('ko-KR')}`, 'muted']);
      }
    }
    const w = valueAt(it, win);
    lines.push([`${win}세션 등락`, pctText(w?.ret ?? null) ?? '값 없음', tone(w?.ret ?? null)]);
    if (it.shareBp !== null) lines.push([`${view.parent.name} 안 비중`, shareText(it.shareBp) ?? (it.shareBlank ?? NO_REASON)]);
    lines.push([it.kind === 'INSTRUMENT' ? '시총' : '시총 합', mcapText(it.mcap, doc.mcap_unit) ?? NO_REASON]);
    if (w?.rank) lines.push([`${win}세션 순위`, `${w.rank.rank} / ${w.rank.of}`]);
    if (q) {
      const n = streakAt(it, axes);
      lines.push(['사분면', `${quadrantWords(q, axes).name}${n !== null ? ` · ${n}거래일째` : ''}`, 'muted']);
    }
    return { title: it.code ? `${it.name} ${it.code}` : it.name, lines };
  }

  // ─── 폰(2026-10-26 폰 문법) — 원 말풍선은 손가락으로 뜨지 않는다: 고른 대상 한 행(그림 바로 아래) + 누르면 같은 값을 아래 시트로 ───
  let pickSheet = $state(false);
  // 고른 것이 풀리면(단계 이동 · 시장 바꿈) 시트 열림도 푼다 — 다음 고름에 시트가 저절로 뜨지 않게.
  $effect(() => {
    if (!selItem) pickSheet = false;
  });
  const sheetTip = $derived(pickSheet && selItem ? tipFor(selItem.key) : null);
  /** 시트 이름–값 줄 = 말풍선 줄 그대로(색은 등락 줄만). */
  const tipFacts = (t: NonNullable<ReturnType<typeof tipFor>>): Fact[] => t.lines.map(([label, value, tn]) => ({ label, value, tone: tn === 'up' ? 'up' : tn === 'down' ? 'down' : null }));
  /** 고른 대상 행의 회색 줄 — 사분면(머문 거래일) · 창 등락. */
  function pickLine(it: FlowItem): string {
    const q = quadrantAt(it, axes);
    const n = streakAt(it, axes);
    const w = valueAt(it, win);
    return [q ? `${quadrantWords(q, axes).name}${n !== null ? ` ${n}거래일째` : ''}` : null, `${win}세션 ${pctText(w?.ret ?? null) ?? '값 없음'}`].filter(Boolean).join(' · ');
  }
  const signTone = (v: number | null): 'up' | 'down' | null => (v === null ? null : v > 0.0049 ? 'up' : v < -0.0049 ? 'down' : null);

  function diveLabel(key: string): string | null {
    const it = view?.items.find((x) => x.key === key);
    if (!it) return null;
    return it.kind === 'SECTOR' ? '분야 보기' : it.kind === 'FIELD' ? '종목 보기' : '관계망';
  }

  /** 흐름의 표시 전환 — 일별 히트맵은 섹터 · 분야 단계에서만 고를 수 있다. */
  const BASES = $derived<{ id: FlowBasis; label: string }[]>([
    { id: 'rotation', label: '회전 산점도' },
    ...(heatOk ? [{ id: 'heatmap' as const, label: '일별 히트맵' }] : []),
    { id: 'fund', label: '분기 펀드' },
  ]);
  const basisShown = $derived<FlowBasis>(flowState.basis === 'heatmap' && !heatOk ? 'rotation' : flowState.basis);
  const sectorName = (id: string) => doc?.sectors.find((x) => x.id === id)?.name ?? id;
</script>

{#snippet countsLine(doc: SectorGraphData, map: MarketMapData)}
  {@const lake = map.bot.lake}
  <p class="counts">
    {WORD[doc.market]} {doc.counts.instruments.toLocaleString('ko-KR')}종목 · 분야 {doc.counts.fields} · 분류 있음 {doc.counts.in_fields.toLocaleString('ko-KR')}{doc.counts.unassigned ? ` · 분류 없음 ${doc.counts.unassigned.toLocaleString('ko-KR')}(지도 밖)` : ''} · 시총 있음 {map.counts.mcap_known.toLocaleString('ko-KR')} · 봇 레이크 일봉 {lake.nodes_with_bars.toLocaleString('ko-KR')}종목{map.bot.bound_count > 0 ? ` · 배포 종목 ${map.bot.bound_count}` : ''}{map.bot.candidate_count > 0 ? ` · 열린 후보 ${map.bot.candidate_count}` : ''}{map.bot.held_count > 0 ? ` · 보유 ${map.bot.held_count}` : ''}
  </p>
{/snippet}

{#snippet flowControls()}
  {#if controls}{@render controls()}{:else}<Segmented label="시장" options={MARKETS} value={market} onchange={setMarket} />{/if}
  <Segmented
    label="표시"
    options={BASES}
    value={basisShown}
    onchange={(v) => {
      stopPlay();
      flowState.t = null;
      flowState.basis = v;
    }}
  />
{/snippet}

<svelte:window onkeydown={onKey} />

<div class="flow">
  {#if !doc && gState.kind === 'error'}
    <ErrorState error={gState.error} retryAt={gState.retryAt} pending={false} />
  {:else if useHeat}
    <!-- 일별 히트맵(표시 전환) — 섹터 행 · 분야 펼침, 요약은 히트맵 맨 위 한 줄. 들어와 있던 섹터는 펼친 채로. -->
    {#key `${market}|${path.sector ?? ''}`}<RotationHeatmap {market} focus={path.sector} controls={flowControls} />{/key}
  {:else if !doc || !view || !display || !summary}
    <div class="sk"><SkLines lines={10} /></div>
  {:else}
    <!-- 요약(맨 위) — 서버 값만 -->
    {@const pw = view.parentWindows.find((w) => w.window === win)}
    <!-- 첫 회전 문서가 오기 전(대개 0.1–0.2초)에는 요약·순위·그림을 자리째 감춘다 — 창 기준 값으로 먼저 그렸다 회전 값으로 다시 줄바꿈·줄 세우면
         아래가 밀린다(2026-10-11 perf-gate 390px 24px). 회전 조회가 실패·시간 초과면 rotPending 이 풀려 창 기준으로 보인다. -->
    <div class="settle" class:waiting={rotPending && !rotSeen}>
    {#if useFund && fundData && fundQ}
      <p class="summary">
        <span class="lamp" aria-hidden="true"></span><b>{fundQ.quarter}</b>{fundQ.in_progress ? ' 보고 들어오는 중' : ''} · 펀드·ETF <b class="tnum">{fundQ.funds.toLocaleString('ko-KR')}</b> · 두 분기 보고 <b class="tnum">{fundQ.panel_funds.toLocaleString('ko-KR')}</b> · 섹터 <b class="tnum">{view.items.filter((it) => it.fund).length}</b>
        {#if summary.best && summary.worst}
          {@const b = coords(summary.best, axes).x}
          {@const w = coords(summary.worst, axes).x}
          · 비중 최대 증가 <b>{summary.best.name}</b> <span class="tnum tone-{(b ?? 0) >= 0 ? 'up' : 'down'}">{coordText(b, axes, 'x')}</span> · 최대 감소 <b>{summary.worst.name}</b> <span class="tnum tone-{(w ?? 0) >= 0 ? 'up' : 'down'}">{coordText(w, axes, 'x')}</span>
        {/if}
      </p>
    {:else}
    <p class="summary">
      <span class="lamp" aria-hidden="true"></span><b>{view.parent.name}</b> {win}세션 <span class="tnum tone-{pw?.ret === null || pw?.ret === undefined ? 'none' : pw.ret >= 0 ? 'up' : 'down'}" use:tip={pw?.blank ?? null}>{pctText(pw?.ret ?? null) ?? '값 없음'}</span>
      · {KIND_WORD[view.level]} <b class="tnum">{view.items.length.toLocaleString('ko-KR')}</b> · 선도 <b>{summary.counts.LEAD}</b> · 개선 <b>{summary.counts.IMPR}</b> · 약화 <b>{summary.counts.WEAK}</b> · 침체 <b>{summary.counts.LAG}</b>{summary.unknown ? ` · 값 없음 ${summary.unknown}` : ''}
      {#if summary.best && summary.worst}
        {@const b = coords(summary.best, axes).x}
        {@const w = coords(summary.worst, axes).x}
        · {axes.rot ? `${axes.rot.dates[tInt] ?? ''} 상대 추세` : `${axes.long}세션`} 1위 <b>{summary.best.name}</b> <span class="tnum tone-{(b ?? 0) >= 0 ? 'up' : 'down'}">{coordText(b, axes)}</span> · 최하 <b>{summary.worst.name}</b> <span class="tnum tone-{(w ?? 0) >= 0 ? 'up' : 'down'}">{coordText(w, axes)}</span>
      {/if}
    </p>
    {/if}
    <!-- 경로(흐름 요약) + 조작 -->
    <div class="pathrow">
      <nav class="path" aria-label="탐색 경로">
        {#each crumbs as c, i (c.level)}
          {#if i > 0}<span class="sep" aria-hidden="true">›</span>{/if}
          {#if i < crumbs.length - 1}
            <button type="button" class="crumb" onclick={() => crumbTo(c.level as 'MARKET' | 'SECTOR')}>
              <span class="nm">{c.name}</span> <span class="v tnum tone-{c.value === null ? 'none' : c.value >= 0 ? 'up' : 'down'}">{pctText(c.value, c.unit) ?? '—'}</span>
            </button>
          {:else}
            <span class="crumb here" aria-current="page"><span class="nm">{c.name}</span> <span class="v tnum tone-{c.value === null ? 'none' : c.value >= 0 ? 'up' : 'down'}">{pctText(c.value, c.unit) ?? '—'}</span></span>
          {/if}
        {/each}
        {#if selItem}
          {@const sv = valueAt(selItem, win)?.vs ?? null}
          <span class="sep" aria-hidden="true">›</span>
          <span class="crumb pick"><span class="nm">{selItem.name}</span> <span class="v tnum tone-{sv === null ? 'none' : sv >= 0 ? 'up' : 'down'}">{pctText(sv, '%p') ?? '—'}</span></span>
        {/if}
      </nav>
      <div class="controls">
        {@render flowControls()}
        <Segmented label={useRot ? '순위 창' : '색·순위 창'} options={windows.map((w) => ({ id: String(w), label: `${w}세션` }))} value={String(win)} onchange={(v) => (flowState.window = Number(v))} />
        <label class="search">
          <span class="sr">종목 찾기</span>
          <input type="search" placeholder={viewport.narrow ? '종목 찾기' : '종목 찾기(이름·코드)'} bind:value={query} autocomplete="off" />
          {#if query.trim()}
            <ul class="hits">
              {#each hits as i (doc.rows[i].code)}
                <li><button type="button" onclick={() => pick(i)}>{doc.rows[i].name} <span class="mono">{doc.rows[i].code}</span> <span class="dim">{doc.fields[doc.rows[i].field]?.name ?? ''}</span></button></li>
              {:else}
                <li class="dim">이 지도에 없음</li>
              {/each}
            </ul>
          {/if}
        </label>
      </div>
    </div>

    <!-- 지도 조회(map)는 섹터 그래프보다 늦게 온다 — 줄 자리를 먼저 잡아 아래 그림이 밀리지 않게(2026-10-11 perf-gate 레이아웃 이동 31px). -->
    <!-- 폰은 이 개수 줄을 그림 위에 두지 않고 아래 [축 · 계산 규칙 · 원천] 접힘 안으로(2026-10-26 폰 문법 — 그림 위 회색 두 줄). -->
    {#if !map && !viewport.narrow}<p class="counts" aria-hidden="true">&nbsp;</p>{/if}
    {#if map && !viewport.narrow}{@render countsLine(doc, map)}{/if}
    {#if note}<p class="note">{note}</p>{/if}
    {#if rotFail}<p class="note">상대 추세 회전을 받지 못해 {axesW.long}·{axesW.short}세션 차이로 보인다 — {rotFail}</p>{/if}
    {#if fundFail}<p class="note">{fundFail} — {axesW.long}·{axesW.short}세션 차이로 보인다</p>{/if}
    {#if fundPending}<p class="weight" aria-hidden="true">&nbsp;</p>{/if}
    {#if useFund && fundData}
      <p class="weight" use:tip={fundData.price_basis_text}>{fundData.lag} · 가격 효과 뺀 순매수(서버 계산)</p>
      {#each fundData.coverage_gaps as g (g.data_set)}<p class="weight">{g.data_set} 분기 데이터셋의 펀드별 기여분 적재 전 — {g.affects_report_dates_through} 이전 보고일 합에서 그 데이터셋 펀드가 빠져 있을 수 있음</p>{/each}
    {/if}
    <!-- 회전 조회는 지도보다 늦게 온다 — 가중 기준 줄 자리도 먼저 잡는다(2026-10-11 실측: 이 줄이 늦게 들어와 아래 그림이 31px 밀림). -->
    {#if rotPending}<p class="weight" aria-hidden="true">&nbsp;</p>{/if}
    {#if useRot && rot?.weight_basis?.rule === 'FIXED_ASOF_CAP'}
      <p class="weight" use:tip={rot.weight_basis.note}>표시 전용 가중 · 지금 시가총액</p>
    {:else if useRot && rot?.weight_basis?.rule === 'PIT_CAP'}
      <p class="weight" use:tip={rot.weight_basis.note}>가중 = 그날 시가총액(그날 알 수 있던 값 · {rot.weight_basis.source ? say('dataSource', rot.weight_basis.source, '출처 이름 미등록') : '원천 없음'})</p>
    {/if}

    <div class="work">
      <section class="stage" aria-label="흐름 지도">
        <div class="views">
          <FlowCanvas
            bind:this={canvasRef}
            scene={display.build.scene}
            motion={display.motion}
            sel={flowState.sel}
            {order}
            {tipFor}
            {diveLabel}
            onselect={select}
            ondive={dive}
            onpress={(k) => {
              if (!k.startsWith('I:')) return false;
              openNetwork(k);
              return true;
            }}
          />
        </div>

        <!-- 폰: 원을 누르면 그 대상 한 행(이름 | 가로축 값, 회색 줄 = 사분면 · 창 등락) — 행을 누르면 말풍선 줄 전부를 아래 시트로. -->
        {#if viewport.narrow && selItem}
            {@const c = coords(selItem, axes)}
            {@const words = axisWords(axes)}
            <div class="picked">
              <PhoneRow
                title={selItem.name}
                aside={selItem.code}
                line={pickLine(selItem)}
                value={coordText(c.x, axes, 'x')}
                valueTone={signTone(c.x)}
                note={words.x}
                label="{selItem.name} — 누르면 값 전부"
                onopen={() => (pickSheet = true)}
              />
            </div>
        {/if}

          <div class="under">
            {#if useRot && rot}
              <div class="scrub">
                {#if !reducedMotion()}
                  <button type="button" class="play" aria-label={playing ? '재생 멈춤' : `지난 ${rot.axis.length}거래일 재생`} onclick={togglePlay}>
                    <svg viewBox="0 0 14 14" aria-hidden="true">{#if playing}<path d="M3 2h3v10H3zM8 2h3v10H8z" />{:else}<path d="M3 1.8v10.4L12 7z" />{/if}</svg>
                  </button>
                {/if}
                <label class="track">
                  <span class="sr">시점</span>
                  {#if parentLine}<svg viewBox="0 0 100 28" preserveAspectRatio="none" aria-hidden="true"><path d={parentLine.d} /></svg>{/if}
                  <input
                    type="range"
                    min="0"
                    max={last}
                    step="1"
                    value={tInt}
                    oninput={(e) => {
                      stopPlay();
                      const v = Number((e.currentTarget as HTMLInputElement).value);
                      flowState.t = v >= last ? null : v;
                    }}
                  />
                </label>
                <span class="when tnum">{rot.axis[tInt] ?? ''}{tInt >= last ? ' · 최신' : ''}</span>
                <Segmented label="꼬리" options={tailOptions} value={String(flowState.tail)} onchange={(v) => (flowState.tail = Number(v))} />
              </div>
              <p class="dim">뒤 선 = {view.parent.name} 지수(첫날 100){parentLine ? ` · ${parentLine.lo.toFixed(1)}~${parentLine.hi.toFixed(1)}` : ''}</p>
            {:else if useFund && fundData}
              <div class="scrub">
                {#if !reducedMotion()}
                  <button type="button" class="play" aria-label={playing ? '재생 멈춤' : `지난 ${fundData.quarters.length}분기 재생`} onclick={togglePlay}>
                    <svg viewBox="0 0 14 14" aria-hidden="true">{#if playing}<path d="M3 2h3v10H3zM8 2h3v10H8z" />{:else}<path d="M3 1.8v10.4L12 7z" />{/if}</svg>
                  </button>
                {/if}
                <label class="track">
                  <span class="sr">분기</span>
                  <input
                    type="range"
                    min="0"
                    max={last}
                    step="1"
                    value={tInt}
                    oninput={(e) => {
                      stopPlay();
                      const v = Number((e.currentTarget as HTMLInputElement).value);
                      flowState.t = v >= last ? null : v;
                    }}
                  />
                </label>
                <span class="when tnum">{fundQ?.quarter ?? ''}{fundQ?.in_progress ? ' · 보고 들어오는 중' : tInt >= last ? ' · 최신' : ''}</span>
                <Segmented label="꼬리" options={fundTailOptions} value={String(flowState.fundTail)} onchange={(v) => (flowState.fundTail = Number(v))} />
              </div>
            {/if}
            {#if display.build.hidden > 0}<p class="dim">그림 = 시총 상위 {display.build.scene.items.length + display.build.unplaced.length} · 나머지 {display.build.hidden.toLocaleString('ko-KR')}종목은 순위 목록</p>{/if}
            {#if display.build.unplaced.length}
              <p class="dim" use:tip={display.build.unplaced.map((u) => `${u.name}: ${coordBlank(u, axes, 'y') ?? coordBlank(u, axes, 'x') ?? '값 없음'}`).join('\n')}>{useFund ? '분기 펀드 포지셔닝 값이 없어' : useRot ? '상대 추세 값이 없어' : '창 값이 없어'} 그림에 못 올림 {display.build.unplaced.length} — {display.build.unplaced.slice(0, 6).map((u) => u.name).join(', ')}{display.build.unplaced.length > 6 ? ' 외' : ''}</p>
            {/if}
            <p class="legend">
              {#if useFund}
                <span><i class="up"></i>비중 늘어남</span><span><i class="down"></i>비중 줄어듦</span><span>원 넓이 = 그 분기 섹터 보유 가치(달러)</span>
                {#if flowState.fundTail > 0}<span>꼬리 = 지난 {flowState.fundTail}분기의 자리</span>{/if}
              {:else}
                <span><i class="up"></i>{win}세션 부모보다 더 오름</span><span><i class="down"></i>덜 오름</span><span>원 넓이 = 시총{view.level === 'FIELD' ? '' : ' 합'}</span>
              {/if}
              {#if useRot && flowState.tail > 0}<span>꼬리 = 지난 {flowState.tail}세션(점 = 5세션)</span>{/if}
              {#if view.level === 'FIELD'}<span>점선 고리 = 봇 후보·보유</span><span>둘레 점 = 걸친 섹터 수</span>{/if}<span>▶ = 그림 범위 밖</span>
            </p>
          </div>

        <div class="sources">
          <p>
            기준일 {doc.as_of ?? docReason(doc)} · 기준 종목 {doc.benchmark?.name ?? doc.benchmark?.instrument_id ?? (doc.benchmark?.blank_reason ?? docReason(doc))}
            {#each doc.windows as w (w.window)} · {w.window}세션 시작 {w.base_date ?? reasonText(w.blank_reason)}{/each}
            {#if gState.env} · 생성 {kstStamp(gState.env.generated_at, now.ms)}{/if}
          </p>
          <!-- 원천 · 축 읽는 법 · 계산 규칙 · 계약 공백은 접어 둔다(2026-10-11 승인 — 내용은 그대로, 그림 아래 문단이 길던 것). -->
          <details class="rule">
            <summary>축 · 계산 규칙 · 원천</summary>
          {#if map && viewport.narrow}{@render countsLine(doc, map)}{/if}
          {#if map}
            <p class="dim">
              {#each map.sources_as_of as s (s.source)}<span use:tip={s.blank_reason ?? (s.fetched_at ? `받은 시각 ${s.fetched_at}` : null)}>{say('dataSource', s.source, '출처')} {s.as_of ?? '기준일 없음'}</span> · {/each}
              러너 원천 {map.bot.runtime_source ? say('runtimeSource', map.bot.runtime_source.status, map.bot.runtime_source.status) : NO_REASON}{map.bot.runtime_source?.blank_reason ? ` — ${map.bot.runtime_source.blank_reason}` : ''}
              {#if map.row_defects.length}<span> · 읽지 못한 행 {map.row_defects.length}건은 지도에서 뺌</span>{/if}
            </p>
          {/if}
          {#if useFund && fundData}
            {@const um = fundData.unmapped.find((u) => u.quarter === fundQ?.quarter) ?? null}
            <p class="dim">
              x = 직전 분기 대비 섹터 비중 변화 %p · y = 가격 효과 뺀 순매수 ÷ 직전 분기 섹터 가치 %(두 분기 모두 보고한 펀드만) · 둘 다 서버 값, 가운데 십자 = 변화 0.
              계산 {fundData.computed ? `${fundData.computed.computed_on} · 공개 ${nsStamp(fundData.computed.available_at_ns)}` : '없음'}
              · 분류표 {fundData.taxonomy ? `${fundData.taxonomy.version}(${fundData.taxonomy.file} — 손으로 올리는 판, 시점 판 아님)` : '없음'}
              {#if um}· 섹터를 모르는 종목 {um.instruments.toLocaleString('ko-KR')}개 {usdText(um.value_usd)}(섹터 합에서 빠짐){/if}.
              </p>
          {:else if useRot && rot}
            <p class="dim">x = 상대 추세 · y = 추세 변화(둘 다 100 기준, 서버 {rot.params.k_basis} 정규화) · 십자 = {rot.parent.name}(100·100) · 회전 기준일 {rot.as_of ?? rotReason(rot)} · 계산 {rot.computed_at ? kstStamp(rot.computed_at, now.ms) : rotReason(rot)}</p>
            <details class="rule"><summary>회전 계산 규칙(서버 문장)</summary><p>{rot.rule}</p></details>
          {:else}
            <p class="dim">상대강도 — {doc.rs_desk ?? '데스크 관측(서버 문장 없음)'}. x = {axesW.long}세션 부모 대비 %p, y = {axesW.short}세션 부모 대비 %p(둘 다 서버 값) · 십자 = 부모</p>
          {/if}
          </details>
        </div>
      </section>

      <aside class="ladder-col">
        <!-- 폰은 순위 행을 누르면 고르고 곧바로 그 값 시트(그림까지 올라가지 않아도 되게). -->
        <Ladder {view} items={sorted} {axes} window={win} sel={flowState.sel} sort={flowState.sort} mcapUnit={doc.mcap_unit} {botCodes} {changes} {sectorName} spansOnly={flowState.spansOnly} onsort={(s) => (flowState.sort = s)} onselect={(k) => { select(k); if (viewport.narrow) pickSheet = true; }} ondive={dive} onspans={(on) => (flowState.spansOnly = on)} />
      </aside>
    </div>

    {#if doc.rs_runner}<RunnerSectors block={doc.rs_runner} />{/if}

    <Detail {doc} {map} {path} {view} {axes} window={win} sel={selItem} onnetwork={(code) => openNetwork(`I:${code}`)} />
    </div>
  {/if}
</div>

{#if viewport.narrow}
  <!-- 폰 고른 대상 시트 — 넓은 화면 말풍선과 같은 줄(서버 값) + 안으로 · 종목분석. 수익 분해 · 지금 위치 · 이 종목은 그 아래 상세 구획. -->
  <Sheet open={pickSheet && sheetTip !== null} onclose={() => (pickSheet = false)} label={sheetTip?.title ?? '고른 대상'}>
    {#snippet head()}<h2 class="psh">{sheetTip?.title ?? ''}</h2>{/snippet}
    {#if sheetTip && selItem}
      {@const go = diveLabel(selItem.key)}
      {@const key = selItem.key}
      <div class="psb">
        <FactList label="{sheetTip.title} 값" facts={tipFacts(sheetTip)} />
        {#if go}
          <button type="button" class="pgo press" onclick={() => { pickSheet = false; dive(key); }}>{go} <span aria-hidden="true">→</span></button>
        {/if}
      </div>
    {/if}
  </Sheet>
{/if}

<style>
  .flow {
    display: grid;
    gap: var(--sp-12);
    min-width: 0;
  }

  .sk {
    padding: 8px 0;
  }

  .pathrow {
    display: flex;
    flex-direction: column-reverse;
    gap: 6px;
    padding: 12px 0 4px;
  }

  .path {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 4px 6px;
    min-width: 0;
  }

  .crumb {
    display: inline-flex;
    align-items: baseline;
    gap: 6px;
    padding: 2px 4px;
    border-radius: var(--r-chip);
    color: var(--ink2);
    font-size: 13px;
  }

  button.crumb:hover .nm {
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 4px;
  }

  .crumb.here .nm {
    font-weight: 600;
    color: var(--ink);
  }

  .crumb.pick .nm {
    color: var(--ink);
    font-weight: 600;
  }

  .crumb .v {
    font-family: var(--f-mono);
    font-size: var(--fs-13);
  }

  .sep {
    color: var(--line2);
  }

  .controls {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 10px;
  }

  .search {
    position: relative;
  }

  .search input {
    height: 34px;
    width: 220px;
    padding: 0 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    background: var(--bg);
    color: var(--ink);
    font-size: var(--fs-14);
  }

  .hits {
    position: absolute;
    top: 38px;
    right: 0;
    z-index: 5;
    width: 300px;
    margin: 0;
    padding: 4px;
    list-style: none;
    background: var(--s1);
    border: 1px solid var(--line2);
    border-radius: var(--r-overlay);
    box-shadow: var(--shadow-overlay);
  }

  .hits button {
    width: 100%;
    text-align: left;
    padding: 6px 8px;
    border-radius: var(--r-chip);
    color: var(--ink);
    font-size: var(--fs-13);
  }

  .hits button:hover {
    background: var(--s2);
  }

  .summary {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 6px;
    margin: 0;
    padding: 11px 0;
    border-bottom: 1px solid var(--line);
    font-size: 15px;
    font-weight: 500;
    color: var(--ink2);
    line-height: 1.5;
  }

  .summary .lamp {
    width: 8px;
    height: 8px;
    margin-right: 4px;
    border-radius: 50%;
    background: var(--pt);
  }

  .summary b {
    color: var(--ink);
    font-weight: 600;
  }

  .counts,
  .note {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  /* 순위 칸 = 넉넉히(2026-10-11 감사 — 345px 에 고정 열이 260px 라 "경기소비재"가 세 줄로 접혔다). */
  .work {
    display: grid;
    grid-template-columns: minmax(0, 8fr) minmax(380px, 4fr);
    gap: var(--sp-24);
    align-items: start;
  }

  .stage {
    display: grid;
    gap: 8px;
    min-width: 0;
  }

  .views {
    position: relative;
    height: clamp(440px, calc(100vh - 360px), 660px);
  }

  .under,
  .sources {
    display: grid;
    gap: 2px;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .settle {
    display: contents;
  }

  .settle.waiting {
    visibility: hidden;
  }

  .weight {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .scrub {
    display: flex;
    align-items: center;
    gap: 12px;
    margin: 6px 0 2px;
    flex-wrap: wrap;
  }

  .play {
    flex: none;
    width: 32px;
    height: 32px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    background: var(--s2);
    transition: background-color 120ms var(--ease-out, ease-out);
  }

  .play:hover {
    background: var(--s3);
  }

  .play svg {
    width: 13px;
    height: 13px;
    fill: var(--ink);
  }

  .track {
    position: relative;
    flex: 1 1 220px;
    min-width: 160px;
    height: 32px;
    display: grid;
    align-items: center;
  }

  .track svg {
    position: absolute;
    inset: 2px 0;
    width: 100%;
    height: 28px;
    pointer-events: none;
  }

  .track svg path {
    fill: none;
    stroke: var(--ink3);
    stroke-width: 1.2;
    vector-effect: non-scaling-stroke;
    opacity: 0.6;
  }

  .track input {
    position: relative;
    width: 100%;
    height: 32px;
    margin: 0;
    background: transparent;
    appearance: none;
    -webkit-appearance: none;
    cursor: ew-resize;
  }

  .track input::-webkit-slider-runnable-track {
    height: 2px;
    background: var(--line2);
    border-radius: 1px;
  }

  .track input::-moz-range-track {
    height: 2px;
    background: var(--line2);
    border-radius: 1px;
  }

  .track input::-webkit-slider-thumb {
    -webkit-appearance: none;
    width: 14px;
    height: 14px;
    margin-top: -6px;
    border-radius: 50%;
    background: var(--ink);
    border: 2px solid var(--bg);
  }

  .track input::-moz-range-thumb {
    width: 14px;
    height: 14px;
    border-radius: 50%;
    background: var(--ink);
    border: 2px solid var(--bg);
  }

  .track input:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  .when {
    font-size: var(--fs-12);
    color: var(--ink2);
    white-space: nowrap;
  }

  .rule summary {
    cursor: pointer;
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .rule p {
    margin-top: 4px;
    color: var(--ink3);
    max-width: 75ch;
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 16px;
    margin-top: 4px;
  }

  .legend i {
    display: inline-block;
    width: 9px;
    height: 9px;
    margin-right: 5px;
    border-radius: 50%;
    vertical-align: -1px;
  }

  .legend i.up {
    background: var(--up);
  }

  .legend i.down {
    background: var(--down);
  }

  .dim {
    color: var(--ink3);
  }

  .mono {
    font-family: var(--f-mono);
    font-size: 0.92em;
    color: var(--ink2);
  }

  .tone-up {
    color: var(--up);
  }

  .tone-down {
    color: var(--down);
  }

  .tone-none {
    color: var(--ink3);
  }

  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }

  @media (max-width: 1100px) {
    .work {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  /* 폰 고른 대상 행 · 시트(넓은 화면에서는 그려지지 않는다). */
  .picked {
    border-bottom: 1px solid var(--line);
  }

  .picked :global(.row) {
    border-bottom: 0;
  }

  .psh {
    font-size: var(--fs-h2);
    font-weight: 600;
  }

  .psb {
    padding: 0 16px 24px;
  }

  .pgo {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    width: 100%;
    min-height: 48px;
    margin-top: 16px;
    border-radius: var(--r-chip);
    background: var(--ink);
    color: var(--bg);
    font-size: var(--fs-15);
    font-weight: 600;
  }

  @media (max-width: 760px) {
    .flow {
      --fs-12: var(--fs-aux);
    }

    .views {
      height: min(112vw, 560px);
    }

    /* 폰 조작 = 두 줄(2026-10-26 폰 문법 — 넷이던 것): [지도 · 흐름][표시] / [창][종목 찾기]. 찾기 칸은 44px · 16px(iOS 확대 방지). */
    .search input {
      width: 100%;
      height: 44px;
      font-size: 16px;
    }

    .search {
      flex: 1 1 120px;
      min-width: 0;
    }

    .hits {
      top: 48px;
      width: min(300px, calc(100vw - 32px));
    }

    .hits button {
      min-height: 44px;
      font-size: var(--fs-14);
    }

    /* 위 단계로 가는 경로 단추 · 접힘 머리 = 누름 높이 44px. */
    button.crumb {
      min-height: 44px;
      align-items: center;
    }

    .crumb.here .nm {
      font-size: 13px;
    }

    .rule summary {
      padding: 13px 0;
    }
  }
</style>
