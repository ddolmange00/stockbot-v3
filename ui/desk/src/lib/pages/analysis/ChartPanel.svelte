<script lang="ts">
  /**
   * 차트 칸(종합 · 차트 탭) — `ui.instrument_chart.v1` 봉 + 서버 겹침 값(이동평균 · 볼린저 · 매물대 · 스윙 지지/저항 · 52주 고저)
   * + 러너 레벨 + 공시 핀. 시간틀 = 일봉 · 5분봉 · 1분봉(분봉은 lake 적재 뒤에만 봉이 있고, 없으면 "분봉 적재 전" 한 줄).
   * 겹침 토글은 그릴 것만 고른다 — 값이 없는 겹침은 단추를 끄고 사유를 툴팁에. 원천 메타(읽은 달 · 스키마 · 수신 시각)는 "출처".
   * 실시간(§19): 보고 있는 종목의 수집기 캐시 값을 덧붙인다 — 1분봉은 받은 분봉, 일봉은 정규장 진행 중 봉(공급자 당일 값), 5분봉은
   * 서버를 다시 묻는다(묶기는 서버 일). 분봉은 장외 세션(프리·애프터·주간거래)을 넣을지 고르고, 그 구간은 배경을 칠한다.
   * 미장은 TradingView 위젯을 보조 차트로 볼 수 있다(자체 데이터 — 출처 줄에 명시).
   * 조작은 트레이딩뷰식(2026-10-07 대표님 A안): 도구줄 = 봉 단위 드롭다운 · [지표] 창 · 장외 포함, 차트 왼쪽 위 범례 = 켜진 지표의 이름·인자·값
   * (올리면 숨기기·지우기), 거래량 = 가격 아래 별도 칸.
   * 첫 화면 차트(`budget`, 2026-10-14 개편 D3 가)는 겹침 예산으로 시작한다: 봉 · 거래량 · 20·60일선 · 가장 가까운 지지·저항 띠 하나씩 ·
   * 마지막가 · 봇 레벨(`levels` — 러너 시나리오·보유가 있을 때만 부모가 준다). [차트 읽기]를 켜면 지표 창에서 고른 겹침과
   * `readingLevels`(계획 자리·패턴 시나리오·참고 레벨)가 더해진다 — 고른 상태는 이 뷰어에 남는다.
   */
  import { NO_REASON, reasonText } from '../../blank';
  import { CHART_TFS, isIntradayTf, type ChartData, type ChartEnvelope, type ChartTf } from '../../data/instrument';
  import { desk, requestInstrument } from '../../data/client.svelte';
  import { appendOlder, sliceOlder } from './chartPages';
  import type { FetchError } from '../../data/protocol';
  import StateMark from '../../widgets/state/Mark.svelte';
  import { chartPrefs, setLegend, setReading, setView, toggleExt } from './chartPrefs.svelte';
  import { withLive } from './liveChart';
  import { priceBasisLine } from './chart';
  import TradingViewChart from './TradingViewChart.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import LoadingNote from '../../widgets/state/LoadingNote.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import CandleChart, { type Level, type Mark, type OverlayShow, type PinApi, type PlanBox } from './CandleChart.svelte';
  import { INDICATORS, legendRows, type IndicatorItem, type OverlayKey } from './chartLegend';
  import IndicatorDialog from './IndicatorDialog.svelte';
  import { overlayPrefs, toggleOverlay } from './overlayPrefs.svelte';
  import { setupFocus } from './setupFocus.svelte';
  import { say } from '../../glossary';
  import { defaultSetupKey, focusIn, unjudgedText } from './setups';
  import SourceNote from './SourceNote.svelte';
  import type { BreakMark, StructureZone } from '../../data/instrument';
  import { kstShort, priceText } from './view';
  import { mergeNearLevels } from './chartBudget';
  import { orderDraft } from './orderDraft.svelte';
  import { loadDrawings, saveDrawings, type DrawTool, type Drawing, type LotEvent } from './chartV2';
  import { chartEvents, countByKind, EVENT_ICON_PATH, EVENT_KIND_DEF, EVENT_KINDS, type EventKind } from './chartEvents';
  import EventPins from './chart/EventPins.svelte';
  import SetupSheet from './chart/SetupSheet.svelte';
  import { isPhone } from '../../shell/motion';
  import { faded, itemKey } from './setups';
  import Tabs from '../../widgets/Tabs.svelte';
  import Segmented from '../../widgets/Segmented.svelte';

  let {
    env,
    error,
    pending,
    since = null,
    levels = [],
    readingLevels = [],
    planZones = [],
    runnerZone = null,
    budget = false,
    marks = [],
    height = 380,
    tf = 'D1',
    ontf,
    onretry,
    onlevel,
    onmark,
    anchor = null,
    onanchor,
    bigHref = null,
    onbig,
    setupsInRail = false,
    v2 = false,
    lotEvents = [],
    countdown = null,
  }: {
    env: ChartEnvelope | null;
    error: FetchError | null;
    pending: boolean;
    /** 지금 요청을 보낸 시각(받는 중일 때) — 진행 줄의 경과 시간. */
    since?: number | null;
    levels?: readonly Level[];
    /** [차트 읽기]를 켤 때만 더하는 레벨(계획 자리·패턴 시나리오·참고 레벨) — 예산 보기가 아니면 늘 더한다. */
    readingLevels?: readonly Level[];
    /** 첫 화면 겹침 예산으로 시작(종목분석 첫 화면). 작업면·미니 차트는 끈다. */
    budget?: boolean;
    /** 지금 계획의 자리 상자(일봉 차트에만 — 서버 좌표가 일봉 기준). */
    planZones?: readonly PlanBox[];
    /** 러너 지지 존(세대 17) — 범례 한 줄(상자는 planZones 맨 앞). */
    runnerZone?: StructureZone | null;
    marks?: readonly Mark[];
    height?: number;
    tf?: ChartTf;
    ontf?: (tf: ChartTf) => void;
    onretry: () => void;
    onlevel?: (key: string | null) => void;
    onmark?: (id: string) => void;
    /** 앵커드 VWAP 의 고른 봉(그 봉의 `row_ts`, 유닉스 초) — 부모가 서버 요청 `avwap_anchor` 로 싣는다. */
    anchor?: number | null;
    /** 봉을 골랐거나(그 봉 `row_ts`) 지웠을 때(null) — 주는 부모만 [앵커 고르기]가 생긴다. */
    onanchor?: (ts: number | null) => void;
    /** [차트 크게] 주소 — 주는 부모만 도구줄 끝에 링크가 생긴다. */
    bigHref?: string | null;
    /** [차트 크게] 단추 — 주소 없이 작업면을 여는 부모(종목분석 v2 차트 탭)만. 주소(bigHref)가 있으면 링크가 먼저. */
    onbig?: () => void;
    /** 셋업 머리 줄(판정한 날 · 뺀 봉)을 옆 패널이 말한다 — 범례에서 다시 말하지 않는다(한 사실 한 곳). */
    setupsInRail?: boolean;
    /**
     * 종목분석 v2 차트 탭(2026-10-21 시안 V2StockChart) — 도구줄 = 봉 단위(일 · 주 · 월 · 5분 · 1분) + 묶음 켜고 끄기(지표 · 패턴 · 셋업 · 존 · 이벤트),
     * 왼쪽 그리기 도구줄(그림은 종목마다 이 브라우저에), 아래 칸(거래량 · RSI · MACD · CVD)은 늘 — 칸마다 접기. 예산 보기 · [차트 읽기] 없음.
     */
    v2?: boolean;
    /** 러너 로트의 체결 표식(`/runtime/position` fills — 사실만의 이름). 이벤트 묶음이 켜져 있을 때 봉 위 말풍선으로. */
    lotEvents?: readonly LotEvent[];
    /** 현재가 알약 둘째 줄(세션 남은 시간). */
    countdown?: string | null;
  } = $props();

  const TF_LABEL: Record<string, string> = { D1: '일봉', M5: '5분', M1: '1분', W1: '주봉', MN1: '월봉' };
  /** v2 봉 단위 탭 글자(시안). */
  const TF_TAB: Record<string, string> = { D1: '일', W1: '주', MN1: '월', M5: '5분', M1: '1분' };

  // ── v2 [지표] 펼침 줄(2026-10-25 정민님 "지표 버튼 누르면 뽕 하고 펼쳐지게 · 버튼들이 다 차트 위에 있으니 정신 사납다") ──
  // 지표 묶음(이동평균 · 존)과 사실 아이콘 종류(셋업 · 지난 셋업 · 패턴 · 구조 · 공시 · 매매)를 한 줄 안에서 켜고 끈다. 지난 셋업은 기본 숨김.
  // 묶음 밖 겹침(볼린저 · VWAP · 구조 상자 …)은 [지표 설정] 창 그대로.
  type Group = 'ind' | 'zone' | 'setup' | 'past' | 'pat' | 'struct' | 'news' | 'trade';
  const IND_GROUPS: readonly { key: Group; label: string; keys: readonly OverlayKey[] }[] = [
    { key: 'ind', label: '이동평균', keys: ['ma', 'ema', 'range'] },
    { key: 'zone', label: '존', keys: ['zones'] },
  ];
  /** 아이콘 종류 → 켜고 끄는 묶음. 셋업 · 패턴은 차트 도형(선 · 상자)도 함께 켜고 끈다. */
  const EVENT_GROUP: Readonly<Record<EventKind, Group>> = { setup: 'setup', past: 'past', pattern: 'pat', structure: 'struct', news: 'news', trade: 'trade' };
  const GROUP_OF = new Map<OverlayKey, Group>([['ma', 'ind'], ['ema', 'ind'], ['range', 'ind'], ['zones', 'zone'], ['patterns', 'pat'], ['setups', 'setup']]);
  /** v2 아래 칸 지표 — 켜고 끄기 대신 칸마다 접기(정민님: 칸 켜기 줄 없앰). */
  const V2_PANES: ReadonlySet<OverlayKey> = new Set(['rsi', 'macd', 'cvd']);
  // 폰(시안 ChartM "차트는 단순하게"): 처음에는 이동평균 · 셋업 · 공시 · 매매만 — 존 · 패턴 · 구조는 [지표]에서 켠다.
  const phoneStart = typeof window !== 'undefined' && isPhone();
  let groups = $state<Record<Group, boolean>>({ ind: true, zone: !phoneStart, setup: true, past: false, pat: !phoneStart, struct: !phoneStart, news: true, trade: true });
  /** [지표] 펼침 줄이 열렸나 — 다시 누름 · 바깥 누름 · Esc 로 닫힌다. */
  let toolsOpen = $state(false);
  let toolsWrap = $state<HTMLDivElement | null>(null);
  let toolsTrigger = $state<HTMLButtonElement | null>(null);
  /** 도구줄 폭 — 펼침 줄이 차트 칸 밖(오른쪽 패널)으로 넘지 않게. */
  let barW = $state(0);
  function toolsOutside(e: PointerEvent) {
    if (toolsOpen && toolsWrap && !toolsWrap.contains(e.target as Node)) toolsOpen = false;
  }
  function toolsKey(e: KeyboardEvent) {
    if (toolsOpen && e.key === 'Escape') {
      toolsOpen = false;
      toolsTrigger?.focus({ preventScroll: true });
    }
  }

  // ── v2 그리기(종목마다 이 브라우저 localStorage — 되돌리기 · 다시 · 모두 지우기) ──
  let tool = $state<DrawTool>('cross');
  let magnet = $state(true);
  let drawHidden = $state(false);
  let drawings = $state.raw<Drawing[]>([]);
  let undoStack = $state.raw<Drawing[][]>([]);
  let redoStack = $state.raw<Drawing[][]>([]);
  let saveFailed = $state(false);
  const drawKey = $derived(env?.data ? `${env.data.market}/${env.data.symbol}` : null);
  let drawFor: string | null = null;
  $effect(() => {
    const key = drawKey;
    if (!v2 || key === drawFor) return;
    drawFor = key;
    drawings = key ? loadDrawings(key) : [];
    undoStack = [];
    redoStack = [];
    tool = 'cross';
  });
  function commitDrawings(next: Drawing[]) {
    undoStack = [...undoStack.slice(-49), drawings];
    redoStack = [];
    drawings = next;
    if (drawKey) saveFailed = !saveDrawings(drawKey, next);
  }
  function undo() {
    const prev = undoStack.at(-1);
    if (!prev) return;
    undoStack = undoStack.slice(0, -1);
    redoStack = [...redoStack, drawings];
    drawings = prev;
    if (drawKey) saveFailed = !saveDrawings(drawKey, prev);
  }
  function redo() {
    const next = redoStack.at(-1);
    if (!next) return;
    redoStack = redoStack.slice(0, -1);
    undoStack = [...undoStack, drawings];
    drawings = next;
    if (drawKey) saveFailed = !saveDrawings(drawKey, next);
  }
  const TOOL_NOTE: Partial<Record<DrawTool, string>> = { trend: '추세선 · 차트에서 두 점을 누르세요', hline: '수평선 · 차트에서 한 점을 누르세요', rect: '사각형 · 두 꼭짓점을 누르세요', fib: '피보나치 되돌림 · 고점과 저점을 누르세요', text: '텍스트 · 적을 자리를 누르세요' };
  const toolNote = $derived(TOOL_NOTE[tool] ? `${TOOL_NOTE[tool]}${magnet ? ' · 자석 켜짐(봉 시 · 고 · 저 · 종)' : ''}` : drawHidden && drawings.length ? `내 그림 ${drawings.length}개 숨김 · 눈 단추로 다시 표시` : null);
  const TOOLS: readonly { key: DrawTool; label: string; d: string }[] = [
    { key: 'cross', label: '십자선', d: 'M12 3v18M3 12h18' },
    { key: 'trend', label: '추세선', d: 'M5 19L19 5M3.5 19a1.5 1.5 0 1 0 3 0a1.5 1.5 0 1 0-3 0M17.5 5a1.5 1.5 0 1 0 3 0a1.5 1.5 0 1 0-3 0' },
    { key: 'hline', label: '수평선', d: 'M3 12h18M6 9v6' },
    { key: 'rect', label: '사각형', d: 'M4 6h16v12H4z' },
    { key: 'fib', label: '피보나치 되돌림', d: 'M3 5h18M3 10h18M3 14h18M3 19h18M6 19L18 5' },
    { key: 'text', label: '텍스트', d: 'M5 7V5h14v2M12 5v14M9 19h6' },
  ];
  /** 첫 쪽(서버 최신 봉) — 위 조회가 들고 있는 봉투. */
  const first = $derived(env?.data ?? null);
  const resetKey = $derived(first ? `${first.market}/${first.symbol}/${first.tf}/${chartPrefs.ext ? 'ext' : 'reg'}` : null);

  // ── 지난 쪽(서버 `before` 커서, 분봉·일·주·월봉) — 왼쪽 끝에 닿으면 한 쪽씩 받아 첫 쪽 앞에 잇는다. 첫 쪽이 다시 와도
  // 받아 둔 지난 쪽은 그대로(첫 쪽 첫 봉보다 앞선 봉만 붙인다 — `chartPages`). 옛 서버(has_older 없음)는 넘기기 없음.
  let older = $state.raw<{ key: string; data: ChartData } | null>(null);
  let olderBusy = $state(false);
  let olderError = $state<string | null>(null);
  const joinedPages = $derived.by(() => {
    if (!first) return { data: null, conflict: false };
    if (!older || older.key !== resetKey) return { data: first, conflict: false };
    const head = first.row_ts?.[0];
    const merged = appendOlder(first, head === undefined ? older.data : sliceOlder(older.data, head));
    return merged ? { data: merged, conflict: false } : { data: first, conflict: true };
  });
  // 가격 기준이 바뀌었으면(그사이 계수가 알려짐) 받아 둔 지난 쪽을 버린다 — 다시 왼쪽으로 가면 새 기준으로 받는다.
  $effect(() => {
    if (joinedPages.conflict) {
      older = null;
      olderError = `가격 기준이 바뀌어 받아 둔 지난 ${pageUnit(first?.tf)}을 버림 — 왼쪽으로 가면 새 기준으로 다시 받음`;
    }
  });
  const data = $derived(joinedPages.data);
  /** 넘기는 봉의 이름(안내 글자). */
  function pageUnit(tf: string | undefined): string {
    return tf && isIntradayTf(tf) ? '분봉' : (TF_LABEL[tf ?? ''] ?? '봉');
  }

  async function loadOlder() {
    const d = data;
    const key = resetKey;
    if (!d || !key || olderBusy || d.has_older !== true || d.older_cursor === null) return;
    const unit = pageUnit(d.tf);
    olderBusy = true;
    olderError = null;
    let cursor = d.older_cursor;
    try {
      // 빈 쪽(서버가 아직 해독하지 않은 날만 읽고 멈춤)이면 커서를 따라 몇 번 더.
      for (let tries = 0; tries < 5; tries += 1) {
        const outcome = await requestInstrument({ kind: 'chart', market: d.market, symbol: d.symbol, tf: d.tf as ChartTf, ext: chartPrefs.ext, before: cursor, ...(anchor !== null ? { avwapAnchor: anchor } : {}) });
        if (key !== resetKey) return;
        if (outcome.kind !== 'ready') {
          olderError = `지난 ${unit}을 받지 못함 — ${outcome.error.message}`;
          return;
        }
        const page = (outcome.env as ChartEnvelope).data;
        // 일봉 색인이 아직 그 달들을 다 읽지 못함(서버 PARTIAL·NOT_READY) — 잇지 않고, 다음에 왼쪽 끝에 닿으면 다시 받는다.
        if (page.completeness !== 'COMPLETE') {
          olderError = `지난 ${unit} 색인 준비 중 — ${page.completeness_blank_reason ?? '잠시 뒤 왼쪽 끝에서 다시 받음'}`;
          return;
        }
        const held = older && older.key === key ? older.data : null;
        const joined = held ? appendOlder(held, page) : page;
        if (!joined) {
          older = null;
          olderError = `가격 기준이 바뀌어 받아 둔 지난 ${unit}을 버림 — 왼쪽으로 가면 새 기준으로 다시 받음`;
          return;
        }
        older = { key, data: joined };
        if (page.bars?.length || page.has_older !== true || page.older_cursor === null) return;
        cursor = page.older_cursor;
      }
    } finally {
      olderBusy = false;
    }
  }

  /** 이 차트 종목의 실시간 값(다른 종목의 것이면 null). */
  const live = $derived(data && desk.live && desk.live.market === data.market && desk.live.symbol === data.symbol ? desk.live : null);
  const view = $derived(data ? withLive(data, live, live ? desk.liveBars : [], chartPrefs.ext) : null);
  const hasExtended = $derived(!!view?.sessions?.some((s) => s !== null && s !== 'REGULAR'));
  /** 셋업 검색 행에서 넘어온 강조(이 종목일 때만) — 그 셋업이 이 차트 겹침에 있을 때만 차트·범례에 건다. */
  const focus = $derived(data ? setupFocus.of(data.market, data.symbol) : null);
  /**
   * 그리는 셋업(정민님 10-19 — 셋업 줄을 고르면 그 셋업 도형으로 바뀐다): 고른 셋업이 이 겹침에 있으면 그것, 아니면 서버 순서의 첫 살아 있는
   * 셋업(오른쪽 패널의 첫 선택과 같은 규칙 — `defaultSetupKey`).
   */
  const focusKey = $derived(focus && focusIn(data?.overlays?.setups, focus.key) ? focus.key : defaultSetupKey(data?.overlays?.setups?.items));
  const tvMode = $derived(data?.market === 'US' && chartPrefs.view === 'tv');

  // 실시간이 서버 차트를 다시 받을 때: 처음 받은 캐시가 한꺼번에 왔다(reload) · 5분봉에 새 분이 들어왔다(묶기는 서버) ·
  // 1분봉 뒤에 붙인 봉이 30개를 넘었다(겹침 값을 서버에서 새로).
  let refetchTimer: ReturnType<typeof setTimeout> | null = null;
  function refetchSoon(ms: number) {
    if (refetchTimer) return;
    refetchTimer = setTimeout(() => {
      refetchTimer = null;
      onretry();
    }, ms);
  }
  $effect(() => {
    if (live?.reload) refetchSoon(500);
  });
  // 위에 연 드로어가 닫혀 이 종목 보기가 다시 시작되면 그동안 쌓인 캐시를 서버에서 다시 받는다.
  let heldKey: string | null = null;
  $effect(() => {
    const key = desk.liveKey;
    const mine = data ? `${data.market}/${data.symbol}` : null;
    if (mine && key === mine && heldKey !== null && heldKey !== mine) refetchSoon(300);
    heldKey = key;
  });
  $effect(() => {
    const n = desk.liveBars.length;
    const last = desk.liveBars.at(-1)?.ts ?? 0;
    if (!live || !data || n === 0) return;
    void last;
    if (data.tf === 'M5') refetchSoon(3_000);
    else if (data.tf === 'M1' && (view?.appended ?? 0) >= 30) refetchSoon(1_000);
  });
  $effect(() => () => {
    if (refetchTimer) clearTimeout(refetchTimer);
  });

  // 실시간 줄(가격 · 매도1/매수1 · 세션 · 수신)은 없앴다 — 가격 · 등락 · 세션 · 시각은 종목분석 머리 한 곳, 호가는 호가 칸(정민님 10-19 "가격 한 줄, 위에").
  const ov = $derived(data?.overlays ?? null);
  const shownTfs = $derived(
    (data?.timeframes ?? [])
      .filter((t) => (CHART_TFS as readonly string[]).includes(t.tf))
      .sort((a, b) => CHART_TFS.indexOf(a.tf as ChartTf) - CHART_TFS.indexOf(b.tf as ChartTf)),
  );
  const intraday = $derived(data ? isIntradayTf(data.tf) : false);
  /** 이동평균 창의 단위(범례) — 봉 한 개가 무엇인지. */
  const MA_UNIT: Record<string, string> = { D1: '일', W1: '주', MN1: '개월', M5: '봉', M1: '봉' };
  /** TradingView 위젯 간격. */
  const TV_INTERVAL: Record<string, string> = { D1: 'D', W1: 'W', MN1: 'M', M5: '5', M1: '1' };

  let indicatorsOpen = $state(false);
  /** 앵커 고르기 — 켜져 있으면 차트에서 누른 봉이 앵커드 VWAP 의 앵커가 된다. */
  let picking = $state(false);
  let pickNote = $state<string | null>(null);
  /** 누른 봉(차트 봉 번호) → 그 봉의 서버 `row_ts`. 실시간으로 덧붙인 봉은 서버가 아직 모르는 봉이라 고르지 않는다. */
  function pickAnchor(index: number) {
    const ts = data?.row_ts?.[index];
    if (ts === undefined) {
      pickNote = '실시간으로 덧붙인 봉은 앵커로 고를 수 없음 — 받은 봉을 누르세요';
      return;
    }
    picking = false;
    pickNote = null;
    onanchor?.(ts);
  }
  /** 범례 눈 단추로 잠깐 숨긴 겹침(이 화면만) — 지우기(×)는 설정에서 끈다. */
  let hidden = $state<ReadonlySet<OverlayKey>>(new Set());

  function toggleHidden(key: OverlayKey) {
    const next = new Set(hidden);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    hidden = next;
  }

  function removeOverlay(key: OverlayKey) {
    if (overlayPrefs[key]) toggleOverlay(key);
    if (hidden.has(key)) toggleHidden(key);
  }

  function pickTf(t: ChartTf) {
    ontf?.(t);
  }

  function unavailable(key: keyof OverlayShow): string | null {
    if (!ov) return data?.bars ? '이 응답에 겹침 값 없음' : null;
    switch (key) {
      case 'ma':
        return ov.ma.length ? null : (ov.blank_reason ?? '이동평균 값 없음');
      case 'ema':
        return ov.ema.length ? null : (ov.blank_reason ?? '이 응답에 지수 이동평균 없음(옛 서버)');
      case 'patterns': {
        const p = ov.patterns;
        if (!p) return '이 응답에 차트 패턴 없음(옛 서버)';
        if (!p.items) return p.blank_reason ?? '차트 패턴 값 없음';
        return p.items.length ? null : `최근 ${p.lookback ?? '—'}봉 안에 형성된 패턴 없음`;
      }
      case 'setups': {
        const st = ov.setups;
        if (!st) return '이 응답에 셋업 없음(옛 서버 또는 일봉 아님)';
        if (!st.items) return st.blank_reason ?? '셋업 값 없음';
        if (!st.items.length && st.last_unjudged) return unjudgedText(st.last_unjudged);
        return st.items.length ? null : `최근 ${st.lookback ?? '—'}봉 안에 형성된 셋업 없음`;
      }
      case 'bollinger':
        return ov.bollinger ? null : (ov.blank_reason ?? '볼린저 값 없음');
      case 'rsi':
        return ov.rsi ? null : '이 응답에 RSI 없음(옛 서버)';
      case 'macd':
        return ov.macd ? null : '이 응답에 MACD 없음(옛 서버)';
      case 'cvd': {
        // 값 있는 봉이 없으면 빈 칸을 그리지 않는다(정민님 10-19) — 까닭(서버 문장) 한 줄은 지표 창 줄의 툴팁으로.
        const cv = ov.cvd;
        if (!cv) return '이 응답에 CVD 없음(옛 서버)';
        if (cv.bars.some((b) => !!b?.candle)) return null;
        return cv.blank_reason ?? cv.bars.find((b) => b?.why)?.why ?? 'CVD 값 있는 봉 없음';
      }
      case 'profile':
        return ov.volume_profile?.bins ? null : (ov.volume_profile?.blank_reason ?? '매물대 분포 없음');
      case 'swings':
        return ov.swings?.pivots ? null : (ov.swings?.blank_reason ?? '스윙 값 없음');
      case 'zones': {
        const z = ov.zones;
        if (!z) return '이 응답에 존 목록 없음(옛 서버)';
        return z.supports.length || z.resistances.length || z.broken.length ? null : (z.blank_reason ?? '그릴 존 없음');
      }
      case 'range':
        return ov.range_52w && ov.range_52w.high !== null ? null : (ov.range_52w?.blank_reason ?? '252세션 범위 없음');
      case 'vwap':
      case 'vwapBands':
        if (!ov.vwap) return '이 응답에 세션 VWAP 없음(옛 서버)';
        return ov.vwap.session ? null : (ov.vwap.session_blank_reason ?? '세션 VWAP 값 없음');
      case 'avwap':
        if (!ov.avwap.length) return '이 응답에 앵커드 VWAP 없음(옛 서버)';
        return ov.avwap.some((a) => a.series) ? null : (ov.avwap.find((a) => a.series_blank_reason)?.series_blank_reason ?? '앵커드 VWAP 값 없음');
      case 'structure':
      case 'orderBlocks':
      case 'fvg': {
        const s = ov.structure;
        if (!s) return '이 응답에 시장구조 없음(옛 서버)';
        if (s.blank_reason) return s.blank_reason;
        if (key === 'orderBlocks') return s.order_blocks.length ? null : '살아 있는 오더블록 없음';
        if (key === 'fvg') return s.fair_value_gaps.length ? null : '살아 있는 FVG 없음';
        return s.breaks.length || s.sweeps.length || s.trendline_breaks.length || s.equal_levels.length ? null : '보이는 구간에 구조 표식 없음';
      }
    }
  }

  /** 겹침 예산 보기 — 첫 화면 차트이고 [차트 읽기]가 꺼져 있다. */
  const lean = $derived(budget && !chartPrefs.reading && !v2);
  /** 예산 보기가 켜는 겹침(값이 있을 때만): 이동평균(20·60일 — 거르기는 차트) · 존(가장 가까운 둘) · 고른 셋업 도형(정민님 10-19). */
  const LEAN_KEYS: ReadonlySet<OverlayKey> = new Set(['ma', 'zones', 'setups']);
  /** 켜져 있고 값이 있는 겹침(범례에 줄이 생긴다). */
  /** v2 — 묶음 겹침은 묶음 단추, 아래 칸 지표는 늘(칸마다 접기), 나머지는 지표 설정 창. */
  function wanted(key: OverlayKey): boolean {
    if (!v2) return lean ? LEAN_KEYS.has(key) : overlayPrefs[key];
    if (key === 'setups') return groups.setup || groups.past;
    const g = GROUP_OF.get(key);
    if (g) return groups[g];
    if (V2_PANES.has(key)) return true;
    return overlayPrefs[key];
  }
  const enabled = $derived<OverlayShow>(Object.fromEntries(INDICATORS.map((d) => [d.key, wanted(d.key) && !unavailable(d.key)])) as OverlayShow);
  /** 차트에 그리는 레벨 — 예산 보기면 봇 레벨만, 아니면 읽기 레벨까지(같은 가격대 이름은 한 표지로 합친다). */
  const drawnLevels = $derived(lean ? levels : mergeNearLevels([...levels, ...readingLevels], data?.bars ?? null, height));
  /** 차트에 그리는 상자 — 예산 보기면 러너 지지 존(러너가 쓰는 값)만. */
  const drawnZones = $derived(lean ? planZones.filter((z) => z.tone === 'runner') : planZones);
  /** 차트에 그리는 겹침 = 켜짐 − 눈 단추로 숨김. */
  const show = $derived<OverlayShow>(Object.fromEntries(INDICATORS.map((d) => [d.key, !!enabled[d.key] && !hidden.has(d.key)])) as OverlayShow);
  /** 서버 겹침이 밝힌 역할(`role`) — 존·패턴·구조(오더블록·FVG 포함)만 싣는다. 나머지 겹침은 밝히지 않음(null). */
  const roleOf = (key: OverlayKey): string | null =>
    key === 'zones' ? (ov?.zones?.role ?? null)
      : key === 'patterns' ? (ov?.patterns?.role ?? null)
        : key === 'structure' || key === 'orderBlocks' || key === 'fvg' ? (ov?.structure?.role ?? null)
          : null;
  /** 지표 창의 켬 표시 = 지금 차트가 그리는 것 — 예산 보기면 예산 겹침(이동평균 · 존), 아니면 고른 겹침. */
  // v2 — 아래 칸 지표(RSI · MACD · CVD)는 늘 있고 칸마다 접기라 지표 설정 창에서 뺀다(눌러도 바뀌지 않는 줄을 두지 않게).
  const indicatorItems = $derived<IndicatorItem[]>(INDICATORS.filter((d) => !v2 || !V2_PANES.has(d.key)).map((d) => ({ ...d, on: wanted(d.key), off: unavailable(d.key), observe: roleOf(d.key) })));
  /**
   * 지표 창에서 하나를 켜고 끔. 예산 보기(첫 화면, [차트 읽기] 꺼짐)는 고른 겹침을 그리지 않으므로(정민님 10-19 "지표 안뜨는거 대다수"),
   * 예산 보기에서 고르면 [차트 읽기]를 켜고 그 겹침을 창이 보이던 반대 상태로 둔다 — 누른 것이 바로 차트에 보인다.
   */
  function toggleIndicator(key: OverlayKey) {
    if (v2) {
      const g = GROUP_OF.get(key);
      if (g) groups = { ...groups, [g]: !groups[g] };
      else if (!V2_PANES.has(key)) toggleOverlay(key);
      return;
    }
    if (!lean) {
      toggleOverlay(key);
      return;
    }
    const want = !LEAN_KEYS.has(key);
    setReading(true);
    if (overlayPrefs[key] !== want) toggleOverlay(key);
  }
  const enabledCount = $derived(INDICATORS.filter((d) => enabled[d.key]).length);
  /** 지표 묶음 단추 옆 수 — 그 묶음이 지금 그리는 것의 수(서버 값의 개수). */
  const indCount = $derived<Record<'ind' | 'zone', number>>({
    ind: (ov?.ma.length ?? 0) + (ov?.ema.length ?? 0) + (ov?.range_52w?.high ? 1 : 0),
    zone: (ov?.zones?.supports.length ?? 0) + (ov?.zones?.resistances.length ?? 0) + (ov?.zones?.broken.length ?? 0),
  });
  /** 지표 묶음이 꺼진 까닭(값이 없으면 단추를 끄고 툴팁에). */
  function groupOff(g: Group): string | null {
    const keys = IND_GROUPS.find((x) => x.key === g)?.keys ?? [];
    const why = keys.map((k) => unavailable(k));
    return why.every((w) => w !== null) ? why.filter(Boolean).join(' · ') : null;
  }

  // ── 사실 아이콘(chartEvents.ts — 서버 사실만, 화면은 자리만) ──
  /** 차트에 그리는 셋업 — 지난 셋업(무효 · 만료)은 [지난 셋업]이 켜졌을 때만, 살아 있는 셋업은 [셋업]이 켜졌을 때만. */
  const drawnOverlays = $derived.by(() => {
    if (!v2 || !ov?.setups?.items) return ov;
    // 고른 셋업(오른쪽 패널 · 시트에서 고름)은 묶음이 꺼져 있어도 그린다 — 지난 셋업을 골랐는데 선이 사라지지 않게.
    const items = ov.setups.items.filter((it) => itemKey(it) === focusKey || (faded(it) ? groups.past : groups.setup));
    return items.length === ov.setups.items.length ? ov : { ...ov, setups: { ...ov.setups, items } };
  });
  const eventSet = $derived(
    v2 && view && data
      ? chartEvents({ bars: view.bars, overlays: ov, marks, lotEvents, times: view.times ?? null, timezone: data.timezone ?? (data.market === 'US' ? 'America/New_York' : 'Asia/Seoul') })
      : { events: [], unplaced: 0 },
  );
  const eventCount = $derived(countByKind(eventSet.events));
  const eventVisible = $derived<Record<EventKind, boolean>>(Object.fromEntries(EVENT_KINDS.map((k) => [k, groups[EVENT_GROUP[k]]])) as Record<EventKind, boolean>);
  /** 아이콘 종류가 비어 있는 까닭(칩을 끄고 툴팁에) — 서버 사유 문장이 있으면 그것. */
  function eventOff(k: EventKind): string | null {
    if (eventCount[k]) return null;
    switch (k) {
      case 'setup':
        return unavailable('setups') ?? (eventCount.past ? `살아 있는 셋업 없음 — 지난 셋업 ${eventCount.past}개` : '보이는 봉에 셋업 없음');
      case 'past':
        return ov?.setups?.items ? '무효 · 만료된 셋업 없음' : (unavailable('setups') ?? '셋업 값 없음');
      case 'pattern':
        return unavailable('patterns') ?? '보이는 봉에 패턴 없음';
      case 'structure':
        return ov?.structure?.blank_reason ?? (ov?.structure ? '보이는 봉에 구조 돌파 · 52주 고가 없음' : '이 응답에 시장구조 없음(옛 서버)');
      case 'news':
        return data?.tf === 'D1' ? '이 종목 차트 구간에 공시 없음 · 예정 일정(실적 · 전환사채)은 이 차트 응답에 없음' : '공시 표식은 일봉에서';
      case 'trade':
        return '이 종목 러너 체결 없음';
    }
  }
  /** [지표] 펼침 줄의 칸(순서 = 펼쳐지는 순서). 지표 묶음 → 지표 설정 · 장외 · 앵커 → 구분 → 사실 아이콘 종류(범례 겸). */
  type ToolPart =
    | { id: string; kind: 'ind'; g: Group; label: string }
    | { id: string; kind: 'dialog' | 'ext' | 'avwap' | 'unanchor' | 'reading' | 'gap' }
    | { id: string; kind: 'ev'; k: EventKind };
  const toolParts = $derived<ToolPart[]>([
    ...(v2 ? IND_GROUPS.map((g): ToolPart => ({ id: `ind:${g.key}`, kind: 'ind', g: g.key, label: g.label })) : []),
    { id: 'dialog', kind: 'dialog' },
    ...(intraday ? [{ id: 'ext', kind: 'ext' } as ToolPart] : []),
    ...(onanchor && show.avwap ? [{ id: 'avwap', kind: 'avwap' } as ToolPart] : []),
    ...(onanchor && show.avwap && anchor !== null ? [{ id: 'unanchor', kind: 'unanchor' } as ToolPart] : []),
    ...(budget && !v2 ? [{ id: 'reading', kind: 'reading' } as ToolPart] : []),
    ...(v2 ? [{ id: 'gap', kind: 'gap' } as ToolPart, ...EVENT_KINDS.map((k): ToolPart => ({ id: `ev:${k}`, kind: 'ev', k }))] : []),
  ]);
  function focusSetup(key: string) {
    const it = ov?.setups?.items?.find((x) => itemKey(x) === key);
    if (it && data) setupFocus.set(data.market, data.symbol, it);
  }

  /** 큰 하루 변동 표지 수(서버 `break_marks`) — 범례 글자만. */
  const pendingBreaks = $derived(data?.break_marks?.filter((m) => m.status === 'PENDING_VERIFICATION').length ?? 0);
  const checkedBreaks = $derived(data?.break_marks?.filter((m) => m.verdict !== null).length ?? 0);

  /** 판정 근거(서버가 준 주소) — 새 창, 이 창과 끊어서. http(s) 만. */
  function openEvidence(mark: BreakMark) {
    const url = mark.verdict?.evidence_url;
    if (url && /^https?:\/\//.test(url)) window.open(url, '_blank', 'noopener,noreferrer');
  }

  const sourceLines = $derived(
    data
      ? [
          // 차트 아래 줄에 있던 존 · 러너 지지 존 사유(정민님 10-19 "잡음") — 출처 툴팁으로 접는다.
          show.zones && ov?.zones?.runner ? `${lean ? '가장 가까운 지지·저항 띠' : '지지·저항 존'} — ${ov.zones.runner}` : null,
          runnerZone && runnerZone.status !== 'READY' ? `러너 지지 존 없음 — ${reasonText(runnerZone.blank_reason, runnerZone.status)}` : null,
          data.tf === 'D1'
            ? `lake 완료 일봉 ${data.bar_count}봉`
            : data.rollup_rule
              ? `lake 완료 일봉을 묶은 ${TF_LABEL[data.tf] ?? data.tf} ${data.bar_count}개`
              : `lake·수집기 캐시 ${TF_LABEL[data.tf] ?? data.tf} ${data.bar_count}개`,
          data.rollup_rule,
          // 가격 기준(서버 DAT-13 뷰) — 옛 서버면 줄 없음.
          priceBasisLine(data.price_basis),
          data.applied_actions.length
            ? `수정에 쓴 기업행위 ${data.applied_actions.map((a) => `${a.ex_date ?? `효력일 — ${NO_REASON}`} ${a.kind}${a.price_factor ? ` ×${a.price_factor}` : ''}`).join(' · ')}`
            : null,
          data.cuts?.length
            ? `가격 단절 ${data.cuts.length}곳(봉 위 '단절' 표식)${data.cuts.length > 5 ? ' · 최근 5곳' : ''} — ${data.cuts.slice(-5).map((c) => `${c.trade_date} ${c.text ?? c.reason}`).join(' · ')}`
            : data.cuts_blank_reason,
          data.price_basis?.overlay_from ? `겹침 값은 마지막 단절 뒤(${data.price_basis.overlay_from}부터)만 계산` : null,
          data.forming_last && data.rollup_rule ? `마지막 봉은 기간이 끝나지 않음(${data.bar_sessions?.at(-1) ?? '—'}세션까지)` : null,
          view && view.appended ? `실시간 덧붙임 ${view.appended}봉(수집기 캐시)` : null,
          // 쪽 넘기기(서버 has_older) — 옛 서버면 줄 없음.
          older && older.key === resetKey ? `지난 ${pageUnit(data.tf)} 이어 받음 — ${data.bars?.[0]?.date ?? '—'}부터` : null,
          data.has_older === false ? `저장된 가장 오래된 ${pageUnit(data.tf)}까지 받음` : data.has_older ? `왼쪽 끝으로 가면 지난 ${pageUnit(data.tf)}을 더 받음` : null,
          data.session_rule,
          data.last_trade_date ? `마지막 거래일 ${data.last_trade_date}` : null,
          data.received_at ? `수신 ${kstShort(data.received_at)}` : null,
          data.months_read.length ? `읽은 파티션 ${data.months_read.length}개` : null,
          data.schema_versions.length ? `스키마 ${data.schema_versions.join(', ')}` : null,
          ov?.rule_version ? `겹침 규칙 ${ov.rule_version}` : null,
          ov?.zones?.rule_version
            ? `존 규칙 ${ov.zones.rule_version} · 존 ${ov.zones.counts?.zones ?? '—'}개 중 위·아래 각 ${ov.zones.per_side ?? '—'}개${ov.zones.as_of ? ` · ${ov.zones.as_of} 마감 기준` : ''}`
            : null,
          ov?.structure?.rule_version && (show.structure || show.orderBlocks || show.fvg)
            ? `구조 규칙 ${ov.structure.rule_version} · 관측 전용(매매 판단 입력 아님)${ov.structure.higher_tf ? ` · 완료 ${ov.structure.higher_tf === 'W1' ? '주봉' : ov.structure.higher_tf} FVG 포함` : ''}`
            : null,
          ov?.patterns?.rule_version && show.patterns
            ? `패턴 규칙 ${ov.patterns.rule_version} · 일봉 스캔 검출기, 최근 ${ov.patterns.lookback ?? '—'}봉 · 관측 전용(매매 판단 입력 아님)`
            : null,
          typeof ov?.input_basis?.completed_count === 'number'
            ? `지표 계산: 완료봉 ${ov.input_basis.completed_count}개 · 진행/미완료봉 제외 ${Array.isArray(ov.input_basis.excluded) ? ov.input_basis.excluded.length : '—'}개`
            : null,
          ov?.input_basis?.analysis_link === 'NOT_LINKED'
            ? '독립 차트 입력 — 저장 분석·러너 판단 입력과 동일 판본 연결 미확인'
            : null,
          // lightweight-charts 라이선스 표기(차트 안 로고 대신).
          '차트: TradingView Lightweight Charts',
        ]
      : [],
  );
</script>


<svelte:window onpointerdown={toolsOutside} onkeydown={toolsKey} />

<div class="panel" style:min-height={!data || data.bars?.length ? `${height + 64}px` : null}>
  {#if data}
    <div class="bar" role="toolbar" aria-label="차트 도구" bind:clientWidth={barW}>
      <!-- 봉 단위 = 데스크 공용 탭(브리핑 서브탭과 같은 미끄러지는 밑줄, 정민님 10-25 "선택표시 형식이 다르다"). 늘 보인다. -->
      <Tabs
        label="봉 단위"
        size="sm"
        items={shownTfs.map((t) => ({ id: t.tf, label: v2 ? (TF_TAB[t.tf] ?? t.tf) : (TF_LABEL[t.tf] ?? t.tf), off: t.available ? undefined : (t.blank_reason ?? '이 봉 단위 값 없음') }))}
        current={tf}
        onselect={(id) => pickTf(id as ChartTf)}
      />
      {#if !tvMode}
        <span class="sep" aria-hidden="true"></span>
        <!-- [지표] 하나 뒤에 켜고 끄기를 모은다 — 누르면 단추들이 트리거 뒤에서 스프링으로 펼쳐진다(motion.css .m-stagger,
             60fps Agora 플레이어 "빠른 단추 줄이 막대 뒤에서 솟음" · motion-primitives Toolbar Expandable). 다시 누름 · 바깥 · Esc 로 접힌다. -->
        <div class="xwrap" bind:this={toolsWrap}>
          <button type="button" class="tb xtrig press" class:on={toolsOpen} aria-expanded={toolsOpen} aria-controls="chart-tools" bind:this={toolsTrigger} onclick={() => (toolsOpen = !toolsOpen)}>
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" aria-hidden="true"><path d="M4 18l5-6 4 3 7-9" /></svg>
            지표
            <svg class="chev" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6 9l6 6 6-6" /></svg>
          </button>
          <div id="chart-tools" class="xrow m-fade m-stagger" role="group" aria-label="지표 · 표시" data-open={toolsOpen || undefined} inert={!toolsOpen} style:--n={toolParts.length} style:--room={barW && toolsWrap ? `${Math.max(240, barW - toolsWrap.offsetLeft - 4)}px` : null}>
            {#each toolParts as part, i (part.id)}
              <span class="xi" class:gap={part.kind === 'gap'} style:--i={i}>
                {#if part.kind === 'ind'}
                  {@const off = groupOff(part.g)}
                  <button type="button" class="tg press g-{part.g}" aria-pressed={groups[part.g] && !off} disabled={!!off} use:tip={off} onclick={() => (groups = { ...groups, [part.g]: !groups[part.g] })}><i aria-hidden="true"></i>{part.label}{#if groups[part.g] && !off}<span class="n">{indCount[part.g as 'ind' | 'zone']}</span>{/if}</button>
                {:else if part.kind === 'dialog'}
                  <button type="button" class="tg press" disabled={!data.bars?.length} onclick={() => { toolsOpen = false; indicatorsOpen = true; }}>{v2 ? '지표 설정' : '지표 고르기'}{#if enabledCount && !v2}<span class="n">{enabledCount}</span>{/if}</button>
                {:else if part.kind === 'ext'}
                  <button type="button" class="tg press" aria-pressed={chartPrefs.ext} use:tip={'프리·애프터·주간거래 분봉(지난 거래일 = 분봉 백필, 오늘 = 수집기가 이 종목을 보는 동안 받은 것 — 러너 판단에는 들어가지 않는다)'} onclick={toggleExt}>장외 포함</button>
                {:else if part.kind === 'avwap'}
                  <button type="button" class="tg press" aria-pressed={picking} use:tip={'켠 뒤 차트의 봉을 누르면 그 봉부터의 앵커드 VWAP 을 서버가 그린다(일봉 · 분봉)'} onclick={() => ((picking = !picking), (pickNote = null))}>앵커 VWAP</button>
                {:else if part.kind === 'unanchor'}
                  <button type="button" class="tg press" use:tip={'고른 앵커를 지운다'} onclick={() => onanchor?.(null)}>앵커 지우기</button>
                {:else if part.kind === 'reading'}
                  <button type="button" class="tg press" aria-pressed={chartPrefs.reading} use:tip={'켜면 지표 창에서 고른 겹침 · 계획 자리 · 참고 레벨(거래 집중 · 가치 영역 · 매물대 · 전일 고저)을 더해 그린다. 끄면 봉 · 거래량 · 20·60일선 · 가장 가까운 지지·저항 · 봇 레벨만.'} onclick={() => setReading(!chartPrefs.reading)}>차트 읽기</button>
                {:else if part.kind === 'gap'}
                  <span class="vr" aria-hidden="true"></span>
                {:else if part.kind === 'ev'}
                  {@const def = EVENT_KIND_DEF[part.k]}
                  {@const off = eventOff(part.k)}
                  {@const on = groups[EVENT_GROUP[part.k]] && !off}
                  <button type="button" class="tg ev press" aria-pressed={on} disabled={!!off} use:tip={off} onclick={() => (groups = { ...groups, [EVENT_GROUP[part.k]]: !groups[EVENT_GROUP[part.k]] })}>
                    <svg aria-hidden="true" width="14" height="14" viewBox="0 0 14 14"><path d={EVENT_ICON_PATH[def.icon]} fill={part.k === 'trade' && on ? def.color : 'none'} stroke={def.color} stroke-width="1.6" stroke-linejoin="round" stroke-linecap="round" /></svg>
                    {def.label}{#if !off}<span class="n">{eventCount[part.k]}</span>{/if}
                  </button>
                {/if}
              </span>
            {/each}
          </div>
        </div>
      {/if}
      <span class="grow"></span>
      {#if v2 && toolNote}<span class="older">{toolNote}</span>{/if}
      {#if pending}<LoadingNote label={TF_LABEL[tf] ?? null} {since} />{/if}
      {#if olderBusy}<span class="older">지난 {pageUnit(data.tf)} 받는 중</span>{/if}
      {#if pickNote}<span class="older">{pickNote}</span>{:else if picking}<span class="older">앵커로 쓸 봉을 누르세요</span>{/if}
      {#if data.market === 'US'}
        <Segmented label="차트 원천" options={[{ id: 'ours', label: '우리 차트' }, { id: 'tv', label: 'TradingView' }]} value={tvMode ? 'tv' : 'ours'} onchange={(v) => setView(v as 'ours' | 'tv')} />
      {/if}
      {#if bigHref}
        <a class="tb big press" href={bigHref}>차트 크게 <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M7 17L17 7M9 7h8v8" /></svg></a>
      {:else if onbig}
        <button type="button" class="tb big press" onclick={onbig}>차트 크게 <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M7 17L17 7M9 7h8v8" /></svg></button>
      {/if}
    </div>
    {#if tvMode}
      <TradingViewChart symbol={data.symbol} listing={live?.listing ?? null} interval={TV_INTERVAL[data.tf] ?? 'D'} {height} />
    {:else if view && view.bars.length}
      {#if v2 && saveFailed}<p class="warn">그림 저장 실패 — 이 브라우저의 저장소(localStorage)를 쓸 수 없음 · 이 화면에만 남음</p>{/if}
      <div class="cwrap" class:v2>
      {#if v2}
        <div class="dtb" role="toolbar" aria-label="그리기 도구" aria-orientation="vertical">
          <div class="dtg">
            {#each TOOLS as t (t.key)}
              <button type="button" class="dt" aria-label={t.label} aria-pressed={tool === t.key} use:tip={t.label} onclick={() => (tool = tool === t.key ? 'cross' : t.key)}><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d={t.d} /></svg></button>
            {/each}
          </div>
          <div class="dtg">
            <button type="button" class="dt" aria-label="자석 · 봉 시고저종에 붙이기" aria-pressed={magnet} use:tip={'자석 · 봉 시고저종에 붙이기'} onclick={() => (magnet = !magnet)}><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 3h5v9a2 2 0 0 0 4 0V3h5v9a7 7 0 0 1-14 0zM5 7h5M14 7h5" /></svg></button>
            <button type="button" class="dt" aria-label="내 그림 숨기기" aria-pressed={drawHidden} use:tip={'내 그림 숨기기'} onclick={() => (drawHidden = !drawHidden)}><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12zM9 12a3 3 0 1 0 6 0a3 3 0 1 0-6 0" /></svg></button>
          </div>
          <div class="dtg">
            <button type="button" class="dt" aria-label="실행 취소" disabled={!undoStack.length} use:tip={'실행 취소'} onclick={undo}><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 14L4 9l5-5M4 9h10a6 6 0 0 1 0 12h-3" /></svg></button>
            <button type="button" class="dt" aria-label="다시 실행" disabled={!redoStack.length} use:tip={'다시 실행'} onclick={redo}><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M15 14l5-5-5-5M20 9H10a6 6 0 0 0 0 12h3" /></svg></button>
          </div>
          <div class="dtg">
            <button type="button" class="dt" aria-label="내 그림 모두 지우기" disabled={!drawings.length} use:tip={drawings.length ? `내 그림 ${drawings.length}개 모두 지우기(실행 취소로 되돌림)` : '내 그림 없음'} onclick={() => commitDrawings([])}><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3" /></svg></button>
          </div>
        </div>
      {/if}
      <div class="cmain">
      <CandleChart
        bind:legendOpen={() => chartPrefs.legend, (open) => setLegend(open)}
        bars={view.bars}
        sessions={view.sessions}
        times={view.times}
        timezone={data.timezone}
        market={data.market}
        formingLast={view.formingLast}
        volumeBases={view.bases}
        basisNames={data.volume_bases}
        cuts={data.cuts}
        breakMarks={data.break_marks}
        setupFocus={focusKey}
        onbreak={openEvidence}
        {resetKey}
        levels={drawnLevels}
        planZones={drawnZones}
        marks={v2 ? [] : marks}
        {height}
        overlays={drawnOverlays}
        {show}
        budget={lean}
        volumePane
        label="{data.symbol} {TF_LABEL[data.tf] ?? data.tf} {view.bars.length}개"
        {onlevel}
        {onmark}
        onolder={data.has_older === true ? loadOlder : undefined}
        orderLines={orderDraft.linesFor(data.market, data.symbol)}
        onorderline={(key, price) => orderDraft.drag(key, price)}
        {picking}
        onpick={pickAnchor}
        onplotright={(owner, right) => orderDraft.plotRight(owner, right)}
        {v2}
        pins={v2 ? eventPins : undefined}
        {countdown}
        {tool}
        {magnet}
        {drawings}
        drawingsHidden={drawHidden}
        ondrawing={(d) => commitDrawings([...drawings, d])}
        volumeNote={v2 ? '20일 평균 미제공' : null}
      >
        {#snippet legend(index)}
          {#each legendRows(ov, enabled, index, MA_UNIT[data.tf] ?? '봉', focusKey) as row (row.key)}
            <div class="lr" class:off={hidden.has(row.key)}>
              <span class="ln">{row.name}</span>
              {#if row.args}<span class="la">{row.args}</span>{/if}
              {#each row.values as v, i (i)}<span class="lv" class:strong={v.strong} style:color={v.color ?? null}>{v.text}</span>{/each}
              <span class="acts">
                <button type="button" aria-label="{row.name} {hidden.has(row.key) ? '보이기' : '숨기기'}" onclick={() => toggleHidden(row.key)}>
                  {#if hidden.has(row.key)}
                    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" aria-hidden="true"><path d="M3 3l18 18M10.6 6.1A10 10 0 0 1 12 6c6 0 10 6 10 6a17 17 0 0 1-3.2 3.6M6.6 6.6C3.9 8.3 2 12 2 12s4 6 10 6c1.6 0 3-.4 4.3-1" /></svg>
                  {:else}
                    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" aria-hidden="true"><path d="M2 12s4-6 10-6 10 6 10 6-4 6-10 6S2 12 2 12z" /><circle cx="12" cy="12" r="3" /></svg>
                  {/if}
                </button>
                <button type="button" aria-label="{row.name} 지우기" onclick={() => removeOverlay(row.key)}>
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18" /></svg>
                </button>
              </span>
            </div>
          {/each}
          <!-- 러너 지지 존은 값이 있을 때만 범례에 — 준비 안 됨 사유 문장은 차트 아래 줄로(2026-10-11 D4, 범례가 봉을 가리지 않게). -->
          {#if runnerZone && runnerZone.status === 'READY'}
            <div class="lr">
              <span class="ln">러너 지지 존</span>
              <span class="lv">{#if runnerZone.has_zone}{priceText(runnerZone.lo)}–{priceText(runnerZone.hi)} · 기준 {runnerZone.as_of_date ?? '—'} 종가 {priceText(runnerZone.anchor)}{:else}기준가 {priceText(runnerZone.anchor)} 아래 지지 존 없음{/if}</span>
            </div>
          {/if}
        {/snippet}
      </CandleChart>
      </div>
      </div>
      {#if v2}
        <SetupSheet setups={ov?.setups ?? null} selected={focusKey} onpick={(it) => data && setupFocus.set(data.market, data.symbol, it)} />
      {/if}
      <IndicatorDialog bind:open={indicatorsOpen} items={indicatorItems} ontoggle={toggleIndicator} context={`${data.symbol} · ${TF_LABEL[data.tf] ?? data.tf}`} />
      <p class="legend">
        <!-- 존 · 러너 지지 존 사유는 출처 툴팁으로(정민님 10-19). -->
        {#if drawnZones.some((z) => z.tone !== 'runner') && ov?.zones?.runner}<span class="lg"><i class="box"></i>계획 자리 상자(같은 존 계산)</span>{/if}
        {#if marks.length}<span class="lg">▼ 공시 접수일(같은 날 여럿이면 숫자)</span>{/if}
        {#if marks.some((m) => m.hard)}<span class="lg warn">▼ 경고색 = 러너 공시 규칙이 신규 매수 차단 · 보유 청산 · 불타기 동결을 거는 공시</span>{/if}
        {#if pendingBreaks}<span class="lg">● 검증 대기 {pendingBreaks}곳(원장이 설명하지 못하는 큰 하루 변동 — 자르지 않고 이어 그림)</span>{/if}
        {#if checkedBreaks}<span class="lg">● 검증됨 {checkedBreaks}곳(표식을 누르면 근거)</span>{/if}
        {#if focus && data.tf === 'D1' && !focusIn(ov?.setups, focus.key)}
          <span class="lg">고른 셋업 {focus.name} — 이 차트 겹침에 없음 <button type="button" class="unfocus" onclick={() => setupFocus.clear()}>지우기</button></span>
        {/if}
        {#if show.setups && ov?.setups?.runner_source && ov.setups.runner_source.status !== 'READY'}
          <span class="lg"><StateMark tone="muted" label="러너 기록" reason={reasonText(ov.setups.runner_source.blank_reason, ov.setups.runner_source.status)} text="셋업의 러너 연결·관문 결과 없음 — 러너 기록을 읽지 못함" /></span>
        {/if}
        {#if show.setups && ov?.setups?.excluded_tail && !setupsInRail}
          <!-- 정규장 거래량이 아직 없는 맨 뒤 봉은 판정에서 뺌(서버 excluded_tail) — 판정한 마지막 날만 한 줄, 까닭은 서버 문장. -->
          <span class="lg" use:tip={ov.setups.excluded_tail.text ?? ov.setups.excluded_tail.code}>셋업 판정 {ov.setups.judged_through ?? '—'}까지 · 맨 뒤 {ov.setups.excluded_tail.bars ?? '—'}봉 제외</span>
        {/if}
        {#if show.setups && ov?.setups?.lake_listing === 'BELOW_LIQUIDITY_FLOOR'}
          <span class="lg" use:tip={say('lakeListingDetail', 'BELOW_LIQUIDITY_FLOOR')}>{say('lakeListing', 'BELOW_LIQUIDITY_FLOOR')}</span>
        {/if}
        {#if hasExtended}<span class="lg"><i class="ext"></i>장외 세션(프리·애프터·주간거래 — 러너 판단 제외)</span>{/if}
        {#if view?.formingLast}<span class="lg"><i class="forming"></i>형성 중인 봉</span>{/if}
        <SourceNote lines={sourceLines} />
      </p>
    {:else}
      <p class="empty">{data.bars_blank_reason ?? `봉 없음 — ${reasonText(data.completeness_blank_reason, data.completeness === 'COMPLETE' ? null : data.completeness)}`}</p>
    {/if}
    {#if data.completeness === 'PARTIAL'}
      <p class="warn">{data.completeness_blank_reason ?? '일봉 색인 준비 중 — 일부 달의 봉이 빠져 있음'}</p>
    {/if}
    {#if data.unread.length}
      <p class="warn" use:tip={data.unread.join(' · ')}>읽지 못한 달·파일 {data.unread.length}건 — 그 구간의 봉은 빠져 있음</p>
    {/if}
    {#if data.price_basis?.code === 'UNREADABLE'}
      <p class="warn">{priceBasisLine(data.price_basis)}</p>
    {/if}
    {#if olderError}
      <p class="warn">{olderError}</p>
    {/if}
  {:else if error}
    <ErrorState {error} {pending} onretry={onretry} />
  {:else}
    <div class="sk">
      <LoadingNote label="차트" {since} overlay />
      <Skeleton width="100%" height="{height}px" />
    </div>
  {/if}
  {#if data && error}
    <ErrorState {error} {pending} onretry={onretry} compact />
  {/if}
  {#if !data && !error && !pending}<Blank reason="차트 요청 없음" compact />{/if}
</div>

{#snippet eventPins(api: PinApi)}
  <EventPins {api} events={eventSet.events} visible={eventVisible} {onmark} onsetup={focusSetup} />
{/snippet}

<style>
  .sk {
    position: relative;
  }

  .panel {
    display: grid;
    align-content: start;
    gap: 8px;
    min-width: 0;
  }

  /* 차트 주변 단추·범례는 누르거나 끌어도 글자가 선택되지 않는다(폰에서 차트 제스처가 번져 선택·복사 메뉴가 뜨던 문제). */
  .bar,
  .legend {
    -webkit-user-select: none;
    user-select: none;
    -webkit-touch-callout: none;
  }

  .bar {
    position: relative;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px 4px;
    min-height: 44px;
    padding: 0 2px;
    border-bottom: 1px solid var(--line);
  }

  .tb {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 34px;
    padding: 0 10px;
    border-radius: var(--r-panel);
    font-size: var(--fs-13);
    color: var(--ink2);
    transition:
      background var(--dur-hover) var(--ease),
      color var(--dur-hover) var(--ease);
  }

  .tb:hover:not(:disabled),
  .tb.on {
    background: var(--s2);
    color: var(--ink);
  }

  .tb:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }

  .cnt {
    min-width: 18px;
    padding: 0 5px;
    border-radius: 999px;
    background: var(--s3);
    font-size: var(--fs-12);
    color: var(--ink);
    text-align: center;
  }

  .sep {
    width: 1px;
    height: 20px;
    margin: 0 4px;
    background: var(--line2);
  }

  .grow {
    flex: 1;
  }


  .big {
    text-decoration: none;
  }



  /* 범례 한 줄(차트 안) — 이름 · 인자 · 값, 올리면 숨기기·지우기. */
  .lr {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0 8px;
    min-height: 22px;
    padding: 0 2px;
    border-radius: 4px;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .lr:hover {
    background: color-mix(in srgb, var(--s2) 80%, transparent);
  }

  .lr.off .ln,
  .lr.off .la,
  .lr.off .lv {
    opacity: 0.45;
  }

  .ln {
    color: var(--ink);
  }

  .la {
    color: var(--ink3);
  }

  .lv {
    font-variant-numeric: tabular-nums;
  }

  .lv.strong {
    color: var(--ink);
    font-weight: 600;
  }

  .unfocus {
    padding: 0;
    font: inherit;
    color: var(--ink2);
    background: none;
    border: 0;
    cursor: pointer;
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .unfocus:hover {
    color: var(--ink);
  }

  .acts {
    display: inline-flex;
    gap: 2px;
    visibility: hidden;
  }

  .lr:hover .acts,
  .lr:focus-within .acts {
    visibility: visible;
  }

  .acts button {
    width: 22px;
    height: 22px;
    display: grid;
    place-items: center;
    border-radius: 4px;
    color: var(--ink2);
  }

  .acts button:hover {
    background: var(--s3);
    color: var(--ink);
  }

  @media (pointer: coarse) {
    .acts {
      visibility: visible;
    }

    .tb {
      min-height: 40px;
    }
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px 14px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .lg {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .lg i {
    display: inline-block;
    width: 12px;
    height: 2px;
  }

  .lg i.box {
    width: 10px;
    height: 8px;
    background: var(--ink3);
    opacity: 0.5;
  }

  .lg i.ext {
    width: 12px;
    height: 10px;
    background: var(--pt);
    opacity: 0.25;
  }

  .lg i.forming {
    width: 8px;
    height: 10px;
    border: 1px solid var(--ink2);
    background: transparent;
  }

  .empty {
    padding: 24px 0;
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .warn {
    font-size: var(--fs-12);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  /* [지표] 트리거 + 펼침 줄 — 줄은 트리거 바로 아래 왼쪽 끝에서(트리거 쪽 원점) 떠오르는 유리 층(기능층). 차트를 밀어내지 않는다. */
  .xwrap {
    position: relative;
  }

  .xtrig {
    transition:
      background var(--dur-hover) var(--ease-color),
      color var(--dur-hover) var(--ease-color),
      transform var(--dur-press) var(--ease-out);
  }

  .chev {
    transition: transform var(--dur-drop) var(--ease-out);
  }

  .xtrig[aria-expanded='true'] .chev {
    transform: rotate(180deg);
  }

  .xrow {
    position: absolute;
    left: 0;
    top: calc(100% + 6px);
    z-index: 8;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px;
    width: max-content;
    max-width: var(--room, min(880px, calc(100vw - 48px)));
    padding: 6px;
    border-radius: var(--r-panel);
    background: var(--glass-strong);
    -webkit-backdrop-filter: blur(var(--glass-blur)) saturate(1.4);
    backdrop-filter: blur(var(--glass-blur)) saturate(1.4);
    box-shadow: var(--shadow-overlay), 0 0 0 1px var(--line);
    transform-origin: 16px 0;
    transition:
      opacity var(--dur-drop) var(--ease-out),
      transform var(--dur-drop) var(--ease-out),
      visibility 0s linear 0s;
  }

  .xrow:not([data-open]) {
    opacity: 0;
    visibility: hidden;
    pointer-events: none;
    transform: translate3d(0, calc(-6px * var(--m-shift)), 0) scale(var(--m-scale-from));
    transition:
      opacity var(--dur-drop) var(--ease-out) 60ms,
      transform var(--dur-drop) var(--ease-out) 60ms,
      visibility 0s linear calc(var(--dur-drop) + 60ms);
  }

  @media (prefers-reduced-transparency: reduce) {
    .xrow {
      -webkit-backdrop-filter: none;
      backdrop-filter: none;
      background: var(--s1);
    }
  }

  .xi {
    display: inline-flex;
  }

  .xi.gap {
    padding: 0 4px;
  }

  .vr {
    width: 1px;
    height: 20px;
    background: var(--line);
  }

  /* 켜고 끄는 칩 — 켜짐 = 잉크 + 옅은 면, 꺼짐 = 흐린 글자. 범례 아이콘은 그 종류의 색(선 · 범례 전용 색). */
  .tg {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 32px;
    padding: 0 10px;
    border-radius: 999px;
    font-size: var(--fs-13);
    color: var(--ink3);
    white-space: nowrap;
    transition:
      background var(--dur-hover) var(--ease-color),
      color var(--dur-hover) var(--ease-color),
      transform var(--dur-press) var(--ease-out);
  }

  .tg[aria-pressed='true'] {
    background: var(--s3);
    color: var(--ink);
  }

  @media (hover: hover) and (pointer: fine) {
    .tg:hover:not(:disabled) {
      color: var(--ink);
    }
  }

  .tg:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }

  .tg i {
    display: inline-block;
    width: 12px;
    height: 2px;
    border-radius: 1px;
    background: var(--ink3);
  }

  .tg.g-ind i {
    background: var(--ema-21);
  }

  .tg.g-zone i {
    height: 8px;
    background: color-mix(in srgb, var(--pt) 25%, transparent);
  }

  .tg.ev[aria-pressed='false'] svg {
    opacity: 0.45;
  }

  .tg .n {
    font-size: var(--fs-12);
    color: var(--ink3);
    font-variant-numeric: tabular-nums;
  }

  @media (max-width: 760px) {
    .xrow {
      position: fixed;
      left: 8px;
      right: 8px;
      top: auto;
      bottom: calc(var(--tabbar-h) + 8px + env(safe-area-inset-bottom, 0px));
      z-index: var(--z-popover);
      width: auto;
      max-width: none;
      transform-origin: 50% 100%;
    }

    .xrow:not([data-open]) {
      transform: translate3d(0, calc(8px * var(--m-shift)), 0) scale(var(--m-scale-from));
    }

    .tg {
      height: 44px;
    }
  }

  .cwrap.v2 {
    display: flex;
    gap: 6px;
    align-items: flex-start;
    min-width: 0;
  }

  .cmain {
    flex: 1 1 auto;
    min-width: 0;
  }

  .dtb {
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 4px 0;
  }

  .dtg {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding-bottom: 6px;
    border-bottom: 1px solid var(--line);
  }

  .dtg:last-child {
    border-bottom: 0;
  }

  .dt {
    width: 34px;
    height: 32px;
    display: grid;
    place-items: center;
    border-radius: 6px;
    color: var(--ink2);
  }

  .dt:hover:not(:disabled) {
    background: var(--s2);
    color: var(--ink);
  }

  .dt[aria-pressed='true'] {
    background: var(--s3);
    color: var(--ink);
  }

  .dt:disabled {
    color: var(--line2);
    cursor: default;
  }

  @media (max-width: 700px) {
    .dtb {
      display: none;
    }
  }

  .older {
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
