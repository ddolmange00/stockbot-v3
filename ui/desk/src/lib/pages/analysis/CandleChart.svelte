<script lang="ts" module>
  /** 겹쳐 그리는 수평선 — 서버가 준 가격(10진 문자열)과 그 출처 이름. `key` 는 카드 강조에 쓰는 식별자. */
  export interface Level {
    key: string;
    price: string;
    label: string;
    /** entry = 진입·트리거 · stop = 손절 · target = 목표·익절 · avg = 보유 평단 · leg = 계획 2·3차 · chase = 추격 상한. */
    /** ref = 분석 정본 기술지표의 참고 레벨(거래 집중·가치 영역·매물대·전일 고저) — 흐린 점선. */
    /** pattern = 종목 패턴 시나리오(러너 후보 아님, 서버 `desk_pattern`) — 흐린 촘촘한 점선. */
    /** resting = 매도 자리를 차지한 걸린 매도 주문(`ui.sell_slot.v1` `order`) — 실선. near = 손절선 가까움 가격(같은 모델 `stops[].near_stop`) — 흐린 성긴 점선, 축 표지 없음. */
    tone: 'entry' | 'stop' | 'target' | 'avg' | 'leg' | 'chase' | 'ref' | 'pattern' | 'resting' | 'near';
  }

  /**
   * 차트 위 상자 — 지금 계획의 자리(서버 `ui.symbol_plan.v1` `chart.zones`: 기다리는 자리·손절 근거 존)와
   * 러너 지지 존(`ui.runtime_instrument.v1` `structure_zone`, tone = runner). `from` = 시작 봉 번호.
   */
  export interface PlanBox {
    key: string;
    lo: number;
    hi: number;
    from: number;
    label: string;
    tone: 'wait' | 'stop' | 'runner';
  }

  /** 주문 창의 선(§9-6 D8 가) — 값은 창의 칸, 차트는 그리고 끌기만 넘긴다. limit = 지정가 · stop = 손절 · tp = 익절. */
  export interface OrderLine {
    key: string;
    price: number;
    title: string;
    /**
     * held = 보유 로트의 러너 손절(끌면 올림 제안), raise = 올림 제안(러너가 확인하기 전까지 원래 선은 그대로).
     * tp-held = 걸린 사람의 익절 주문(U9, 끌면 옮김 제안), tp-move = 옮김 제안(러너가 옮기기 전까지 원래 선은 그대로).
     * inval = 무효(종가) 줄(정민님 10-19 줄 기반 주문 창 — 종가로 깨면 로트 전부).
     */
    tone: 'limit' | 'stop' | 'tp' | 'held' | 'raise' | 'tp-held' | 'tp-move' | 'inval';
  }

  /**
   * 차트 위 HTML 층에 사실 아이콘을 놓는 자리 계산(부모의 `pins` 조각이 받는다). `at(봉 번호, 가격)` = 가격 칸 안 좌표(px, 칸 왼쪽 위 기준),
   * 보이는 칸 밖이면 null. 가격이 null 이면 칸 아래 줄(공시 · 일정). `tick` 은 보기(이동 · 확대 · 크기 · 축 끌기)가 바뀔 때마다 오른다.
   */
  export interface PinApi {
    at: (index: number, price: number | null) => { x: number; y: number } | null;
    tick: number;
    /** 가격 칸의 폭 · 높이(px). */
    width: number;
    height: number;
  }

  /** 봉 위 핀(공시 등) — 날짜(거래일)로 붙는다. */
  export interface Mark {
    id: string;
    date: string;
    label: string;
    /** 러너 공시 규칙이 이 공시로 신규 매수 차단 · 보유 청산 · 불타기 동결을 건다(G12) — 핀이 경고색. */
    hard?: boolean;
  }

  /** 겹침 토글 — 켠 것만 그린다(값은 서버 `overlays`). */
  export interface OverlayShow {
    ma?: boolean;
    bollinger?: boolean;
    profile?: boolean;
    /** 옛 단일 스윙 지지·저항 선 + 확정 스윙 표시. */
    swings?: boolean;
    /** 지지·저항 존 상자(서버 `overlays.zones`). */
    zones?: boolean;
    range?: boolean;
    /** 시장구조 표식(BOS/CHoCH·스윕·추세선 돌파) + 동일 고저 — 서버 `overlays.structure`, 관측 전용. */
    structure?: boolean;
    /** 살아 있는 오더블록 상자(서버 `overlays.structure.order_blocks`). */
    orderBlocks?: boolean;
    /** 살아 있는 FVG 상자(서버 `overlays.structure.fair_value_gaps`). */
    fvg?: boolean;
    /** RSI 칸(서버 `overlays.rsi`, 가격 아래 — 작업 차트만). */
    rsi?: boolean;
    /** MACD 칸(서버 `overlays.macd`, 가격 아래 — 작업 차트만). */
    macd?: boolean;
    /** 지수 이동평균(서버 `overlays.ema`). */
    ema?: boolean;
    /** 차트 패턴 두 선·이탈 표식(서버 `overlays.patterns`, 관측 전용). */
    patterns?: boolean;
    /** 셋업(STR-31 — 러너가 매매하는 셋업의 진입·무효·하드 손절 선, 베이스·박스 상자, 피벗; 서버 `overlays.setups`, 일봉). */
    setups?: boolean;
    /** 세션 VWAP(분봉, 서버 `overlays.vwap.session.values`). */
    vwap?: boolean;
    /** 세션 VWAP 의 ±1σ · ±2σ 띠(서버 `overlays.vwap.session.upper_*` · `lower_*`). */
    vwapBands?: boolean;
    /** 앵커드 VWAP(서버 `overlays.avwap[]` — 갭 날 · 스윙 저점 · 252세션 최고가 날 · 고른 봉). */
    avwap?: boolean;
    /** CVD 칸(서버 `overlays.cvd`, 가격 아래 — 작업 차트만). 실측 봉은 속을 채우고 근사 봉은 속을 비운다. */
    cvd?: boolean;
  }

  /** CVD 봉 기준 → 화면 이름(서버 `basis` — 표시 형식만). */
  export const CVD_BASIS_LABEL: Readonly<Record<string, string>> = { MEASURED: '실측', MEASURED_CUMULATIVE: '실측(누적 증가분)', APPROX: '근사', MIXED: '실측 + 근사' };
  /** CVD 누적 기간(서버 `period`) → 화면 이름. */
  export const CVD_PERIOD_LABEL: Readonly<Record<string, string>> = { SESSION: '세션', MONTH: '달', YEAR: '해' };

  /** 앵커드 VWAP 선의 축 이름표(서버 `anchor_kind` → 짧은 이름 — 표시 형식만). */
  export const AVWAP_TITLE: Readonly<Record<string, string>> = { GAP_DAY: 'AVWAP 갭', SWING_LOW: 'AVWAP 저점', HIGH_52W: 'AVWAP 52주고', PICKED: 'AVWAP 고른 봉', EARNINGS: 'AVWAP 실적' };

  /** 이동평균 창별 선 색 — 테마 토큰(tokens.css `--ma-*`), 범례 점과 같은 값. */
  export const MA_COLORS: Readonly<Record<number, string>> = { 5: 'var(--ma-5)', 20: 'var(--ma-20)', 60: 'var(--ma-60)', 120: 'var(--ma-120)' };
  /** 지수 이동평균 창별 선 색 — 테마 토큰(`--ema-*`), 상승·하락 색(빨강·파랑)과 겹치지 않게. */
  export const EMA_COLORS: Readonly<Record<number, string>> = { 8: 'var(--ema-8)', 14: 'var(--ema-14)', 21: 'var(--ema-21)', 55: 'var(--ema-55)' };
</script>

<script lang="ts">
  /**
   * 캔들 차트 — TradingView Lightweight Charts(Apache-2.0, 로고 표시 유지)로 서버 봉을 그대로 그린다(§5.4 A1 · 차트 탭 · P-01 미니 · 후보 미니).
   * 한국 관례 색(상승 빨강 · 하락 파랑), 마지막 종가 점선 + 축 태그, 서버 레벨 선 + 이름표, 거래량 막대, 공시 핀.
   * 겹침(이동평균 · 볼린저 · 매물대 · 지지·저항 존 상자 · 옛 스윙 지지/저항 선 · 52주 고저)은 서버 `overlays` 값만 그린다 — 화면이 지표·존을 계산하지 않는다.
   * 존 상자 = 생성 봉부터 현재(이탈이면 이탈 봉)까지, 진하기 = 서버 강도, 위에 올리면 근거(출처·접촉·생성·확정·마지막 반응).
   * 시장구조(관측 전용, 기본 꺼짐) = BOS/CHoCH·스윕·추세선 돌파 표식, 오더블록·FVG·동일 고저 무채색 상자 — 서버 `overlays.structure` 그대로.
   * 차트 패턴(관측 전용) = 일봉 스캔 검출기가 형성 봉에서 그은 두 선(음영 + 점선 연장)과 종가 이탈 표식 — 서버 `overlays.patterns` 그대로.
   * 장외 세션(프리·애프터·주간거래) 봉 구간은 배경을 칠한다(서버 `sessions` 값). 마지막 봉이 형성 중이면 속을 비운다.
   * 실시간: 같은 종목·시간틀(`resetKey`)에서 마지막 봉만 바뀌거나 한 봉이 붙으면 `series.update` 로 그 봉만 고친다(보던 확대 범위 유지).
   * 상호작용(interactive) — 휠·드래그·핀치·두 번 누르기(처음 범위)는 라이브러리, 봉 위 = 판독줄·툴팁, 기간 단추 = 보이는 봉 수.
   */
  import { onMount, type Snippet } from 'svelte';
  import {
    CandlestickSeries,
    ColorType,
    CrosshairMode,
    HistogramSeries,
    LineSeries,
    LineStyle,
    TickMarkType,
    createChart,
    createSeriesMarkers,
    type AutoscaleInfo,
    type Logical,
    type CandlestickData,
    type ChartOptions,
    type IChartApi,
    type IPriceLine,
    type IRange,
    type ISeriesApi,
    type ISeriesMarkersPluginApi,
    type LineData,
    type MouseEventParams,
    type SeriesMarker,
    type Time,
    type UTCTimestamp,
    type WhitespaceData,
  } from 'lightweight-charts';
  import type { Bar, BreakMark, ChartCut, ChartOverlays, VolumeBasis } from '../../data/instrument';
  import { SESSION_LABEL, type Session } from '../../data/live';
  import { BREAK_LABEL, PERIOD_LABEL, breakLines, breakPlaces, clampWindow, compactCount, cutMarks, decimals, oscDecimals, periodSpan, periodsFor, type Period } from './chart';
  import { PatternLines, SegmentLines, SessionBands, VolumeProfile, ZoneBoxes, extendedRuns, type ZoneBoxPaint } from './chartPrimitives';
  import { HtsCandleSeries, HtsVolumeSeries, type HtsCandle, type HtsCandleOptions, type HtsVolume } from './chartCandles';
  import { patternDraws, patternLabel, patternMarks } from './patterns';
  import { LEVEL_WORD as SETUP_WORD, dimmed, focused, itemKey, setupDraws, setupName } from './setups';
  import { structureAt, structureBoxes, structureLines, structureMarks, zoneEvidenceLines, type StructureBox } from './structure';
  import { priceText } from './view';
  import { qualityText } from '../../blank';
  import { reducedMotion } from '../../shell/motion';
  import { nearestZoneDraws, zoneAt, zoneDraws, zoneLines, type ZoneDraw } from './zones';
  import { edgeZoneLines } from './edge';
  import { AxisPills, Callouts, Drawings, type AxisPillItem, type CalloutItem, type DrawingPaint } from './chartV2Primitives';
  import { TOOL_POINTS, pointIndex, snapPrice, type DrawPoint, type DrawTool, type Drawing } from './chartV2';
  import { TAP_SLOP_PX, axisDragSpan, beginAxisDrag, orderLineAt, scaleIntent, tapAfterRelease, type AxisDrag, type Tap } from './chartScale';
  import { tip } from '../../shell/tooltip.svelte';
  import Segmented from '../../widgets/Segmented.svelte';

  let {
    bars,
    levels = [],
    planZones = [],
    marks = [],
    height = 360,
    interactive = true,
    initialSpan = 120,
    label,
    overlays = null,
    show = {},
    sessions = null,
    times = null,
    market = null,
    formingLast = false,
    volumeBases = null,
    basisNames = null,
    cuts = null,
    breakMarks = null,
    setupFocus = null,
    resetKey = null,
    legend,
    legendOpen = $bindable(true),
    volumePane = false,
    budget = false,
    onlevel,
    onmark,
    onbreak,
    onolder,
    orderLines = [],
    onorderline,
    picking = false,
    onpick,
    onplotright,
    v2 = false,
    callouts = [],
    countdown = null,
    tool = 'cross',
    magnet = false,
    drawings = [],
    drawingsHidden = false,
    ondrawing,
    volumeNote = null,
    pins,
  }: {
    bars: readonly Bar[];
    levels?: readonly Level[];
    /** 지금 계획의 자리 상자(기다리는 자리·손절 근거) — 서버 좌표 그대로, 점선 테두리. */
    planZones?: readonly PlanBox[];
    marks?: readonly Mark[];
    height?: number;
    interactive?: boolean;
    initialSpan?: number;
    label: string;
    overlays?: ChartOverlays | null;
    show?: OverlayShow;
    /** 봉마다 세션(분봉) — 장외 구간 음영. */
    sessions?: readonly (string | null)[] | null;
    /** 봉마다 시작 시각(유닉스 초, 분봉) — 없으면 거래일·시각 글자로. */
    times?: readonly number[] | null;
    /** 분봉 축 글자의 시간대(IANA). */
    timezone?: string | null;
    /** 시장(`KR` · `US`) — 거래량 · CVD 축 단위(만 · 억 / K · M). */
    market?: string | null;
    /** 마지막 봉이 형성 중. */
    formingLast?: boolean;
    /** 봉마다 서버가 밝힌 거래량 기준 코드(분봉) — null = 서버가 밝히지 않은 봉. */
    volumeBases?: readonly (string | null)[] | null;
    /** 거래량 기준 코드 → 서버 글자(`ChartData.volume_bases`). */
    basisNames?: readonly VolumeBasis[] | null;
    /** 서버 가격 기준 뷰가 잇지 못한 자리(`ChartData.cuts`) — 봉 위 표식으로만 그린다(화면은 계수를 계산하지 않음). */
    cuts?: readonly ChartCut[] | null;
    /** 큰 하루 변동 표지(`ChartData.break_marks`) — `검증 대기`·검증된 판정을 봉 위 표식으로만 그린다(판정은 서버 것). */
    breakMarks?: readonly BreakMark[] | null;
    /** 셋업 검색에서 고른 셋업(`setupKey`) — 그 셋업만 또렷하게, 나머지 셋업은 흐리게(부모가 이 겹침에 있을 때만 준다). */
    setupFocus?: string | null;
    /** 이 값이 바뀌면(다른 종목·시간틀) 처음 보기로 — 같으면 확대 범위를 지킨다. 없으면 봉이 바뀔 때마다 처음 보기로. */
    resetKey?: string | null;
    /** 차트 왼쪽 위 범례(트레이딩뷰식) — 인자 = 십자선이 가리킨 봉(없으면 마지막 봉). 주면 위 판독 줄 대신 차트 안에 그린다. */
    legend?: Snippet<[number | null]>;
    /** 범례 펼침(부모가 저장소와 묶는다 — 종목분석 차트 = 기본 접힘). */
    legendOpen?: boolean;
    /** 거래량을 가격 아래 별도 칸으로(작업 차트). 끄면 가격 칸 바닥에 겹친다(미니 차트). */
    volumePane?: boolean;
    /**
     * 첫 화면 겹침 예산(2026-10-14 개편 D3 가) — 이동평균은 20·60일만, 존은 가장 가까운 지지·저항 하나씩(무채색 띠, 이름은 띠 안 말),
     * 축 표지는 마지막가와 봇 레벨(진입·손절·목표·평단)만. 나머지 겹침은 부모가 [차트 읽기]를 켤 때(이 값 false).
     */
    budget?: boolean;
    onlevel?: (key: string | null) => void;
    onmark?: (id: string) => void;
    /** 판정이 있는 큰 하루 변동 표지를 누르면 — 그 판정(근거 주소는 부모가 연다). */
    onbreak?: (mark: BreakMark) => void;
    /** 보는 범위가 왼쪽 끝(첫 봉 근처)에 닿으면 — 지난 봉을 더 받을 수 있는 쪽(분봉)이 준다. 받아 붙인 봉 앞으로 보던 자리는 그대로. */
    onolder?: () => void;
    /**
     * 주문 창의 선(지정가 · 손절 · 익절 — STAGE-BOUNDARIES §9-6 D8 가). 값은 부모(창의 칸) 것: 차트는 그리고, 끌면 손 아래 가격을
     * `onorderline(key, price)` 로 넘긴다(부모가 시장 자릿수로 맞춰 칸과 선을 함께 바꾼다). 끄는 동안 차트 이동 · 확대는 멈춘다.
     */
    orderLines?: readonly OrderLine[];
    onorderline?: (key: string, price: number) => void;
    /** 앵커 고르기(앵커드 VWAP) — 켜져 있으면 봉을 누를 때 공시 핀 대신 `onpick(봉 번호)` 를 부른다(부모가 그 봉의 row_ts 로 서버에 묻는다). */
    picking?: boolean;
    onpick?: (index: number) => void;
    /** 차트 상자(가격축 포함)의 오른쪽 끝(화면 x) — 크기가 바뀔 때마다, 사라지면 null. 주문 창이 이 밖에 자리 잡는다. */
    onplotright?: (owner: symbol, right: number | null) => void;
    /**
     * 종목분석 v2 차트(2026-10-21 시안 V2StockChart) — 가격축 값 알약(이평 · E/X/H · 봇 레벨 · 현재가 + 남은 시간)을 겹치지 않게,
     * 패턴 · 셋업 이름을 봉을 피한 말풍선으로, 존 = 여러 겹 반투명 상자, 고른 셋업 = E~H 옅은 띠, 아래 칸마다 머리(이름 · 값 · 접기).
     */
    v2?: boolean;
    /** 차트 위 말풍선(부모가 주는 것 — 러너 보유 로트의 체결). 봉 번호 · 가격 기준. */
    callouts?: readonly CalloutItem[];
    /** 현재가 알약 둘째 줄 — 지금 세션이 끝날 때까지 남은 시간(부모가 시장 달력 구간으로 센다). 없으면 한 줄. */
    countdown?: string | null;
    /** 그리기 도구(v2) — cross = 그리지 않음. */
    tool?: DrawTool;
    /** 자석 — 누른 점의 가격을 그 봉의 시 · 고 · 저 · 종 가운데 가까운 값으로. */
    magnet?: boolean;
    /** 이 종목의 사용자 그림(부모가 저장소와 묶는다). */
    drawings?: readonly Drawing[];
    drawingsHidden?: boolean;
    /** 그림 하나를 마쳤을 때 — 부모가 목록 · 되돌리기 · 저장을 맡는다. */
    ondrawing?: (d: Drawing) => void;
    /** 거래량 칸 머리의 덧말(서버가 주지 않는 20일 평균의 까닭 등). */
    volumeNote?: string | null;
    /** 차트 위 HTML 아이콘 층(사실 표식 — 부모가 그린다, 자리는 `PinApi`). */
    pins?: Snippet<[PinApi]>;
  } = $props();

  /**
   * 시간틀을 바꿀 때(보기가 바뀜) 봉은 즉시 바꾸고 세로 범위만 240ms 동안 옛 범위 → 새 자동 범위로 옮긴다(명세 모션 "시간틀을 바꾼다"
   * ← TradingView 시간틀 전환, 옆으로 미끄러지지 않음). 시리즈의 autoscaleInfoProvider 가 자동 범위를 보간해 돌려주고, 매 프레임 다시
   * 걸어 차트가 범위를 다시 묻게 한다 — 끝나면 기본 범위 그대로. 모션 줄이기면 즉시.
   */
  const RANGE_EASE_MS = 240;
  let rangeEase: { from: IRange<number>; start: number } | null = null;
  let easeRaf = 0;

  function eased(original: () => AutoscaleInfo | null): AutoscaleInfo | null {
    const target = original();
    if (!rangeEase || !target?.priceRange) return target;
    const k = Math.min(1, (performance.now() - rangeEase.start) / RANGE_EASE_MS);
    const e = 1 - Math.pow(1 - k, 4);
    const { minValue, maxValue } = target.priceRange;
    const from = rangeEase.from;
    return { ...target, priceRange: { minValue: from.from + (minValue - from.from) * e, maxValue: from.to + (maxValue - from.to) * e } };
  }

  function easeRange(from: IRange<number>): void {
    if (reducedMotion() || !candles) return;
    cancelAnimationFrame(easeRaf);
    rangeEase = { from, start: performance.now() };
    const step = () => {
      if (!candles || !rangeEase) return;
      const done = performance.now() - rangeEase.start >= RANGE_EASE_MS;
      if (done) rangeEase = null;
      // A new function each frame: the chart asks the provider again.
      candles.applyOptions({ autoscaleInfoProvider: (original: () => AutoscaleInfo | null) => eased(original) });
      if (!done) easeRaf = requestAnimationFrame(step);
    };
    easeRaf = requestAnimationFrame(step);
  }

  /**
   * 차트 조작(TradingView 처럼) — 휠 = 가로 확대, 차트 끌기 = 이동(자동 범위가 꺼진 동안은 세로도), 가격축 · 시간축 끌기 = 늘이기 ·
   * 줄이기, 축 두 번 누르기 = 그 축을 처음으로. 가격 칸의 가격축은 화면의 손잡이 층이 먼저 받는다(아래 `axisEl` — 손가락도 되게).
   * 미니 차트는 페이지 스크롤 그대로(조작 없음). 주문 선을 끄는 동안만 잠시 끄고 이 값으로
   * 되돌린다 — `chart.options()` 는 라이브러리가 쓰는 객체 그 자체라, 거기서 떠 둔 값은 끄기(false 를 펼쳐 합침)에 같이 덮였다(10-21 원인).
   * 부를 때마다 새 객체(라이브러리가 넘겨받은 객체를 고쳐 쓰므로 나눠 쓰지 않는다).
   */
  function handling(on: boolean): Pick<ChartOptions, 'handleScroll' | 'handleScale'> {
    if (!on) return { handleScroll: false, handleScale: false };
    return {
      handleScroll: { mouseWheel: false, pressedMouseMove: true, horzTouchDrag: true, vertTouchDrag: false },
      handleScale: { mouseWheel: true, pinch: true, axisPressedMouseMove: { time: true, price: true }, axisDoubleClickReset: { time: true, price: true } },
    };
  }

  /** 가격 칸 세로 범위가 사람이 맞춘 것(자동 꺼짐)인가 — 가격축 아래 "자동" 단추. 라이브러리에 바뀜 알림이 없어 손을 뗄 때 읽는다. */
  let manualScale = $state(false);
  /** "자동" 단추 자리 — 가격 칸 아래 끝(px) · 가격축 폭(px). */
  let scaleSlot = $state<{ bottom: number; axis: number } | null>(null);

  function readScale(): void {
    if (!chart || !candles) return;
    const ps = candles.priceScale();
    manualScale = interactive && !ps.options().autoScale;
    bumpPins();
    const pane = chart.panes()[0];
    scaleSlot = manualScale && pane ? { bottom: pane.getHeight(), axis: ps.width() } : null;
  }

  /** 가격 칸을 자동 범위로(종목 · 시간틀 바꿈 · "자동" 단추 · 가격축 두 번 누르기). */
  function setAutoScale(): void {
    candles?.priceScale().applyOptions({ autoScale: true });
    readScale();
  }

  /**
   * 가격 칸의 가격축 끌기(정민님 10-21 · 10-26 "가격축 끌어서 세로 크기 바꾸기") — 가격축 위에 투명한 손잡이 층을 얹어 화면이 직접 받는다.
   * 라이브러리의 가격축 끌기는 마우스로는 됐지만 손가락 세로 끌기를 페이지 스크롤로 넘겨(`handleScroll.vertTouchDrag` 꺼짐 + 상자의
   * `touch-action: pan-y`) 폰에서는 페이지만 움직였다. 이 층은 `touch-action: none` 이라 손가락 · 마우스 · 펜 모두 같은 길:
   * 위로 끌기 = 범위 좁힘(봉이 길어짐), 아래로 = 넓힘, 가운데 = 누른 순간 보이던 범위의 가운데(`chartScale.axisDragSpan`).
   * 끌면 자동 범위가 꺼져 새 봉이 와도 범위를 그대로 두고(같은 보기 — `scaleIntent` keep), 두 번 누르기 · "자동" 단추 · 다른 종목 ·
   * 시간틀로 자동 범위로 돌아간다. 거래량 · 보조 칸의 축은 라이브러리 끌기 그대로(이 층은 가격 칸 높이만 덮는다).
   */
  let axisEl = $state<HTMLDivElement | null>(null);
  /** 손잡이 층 자리 — 그림 칸 오른쪽 끝(px) · 가격축 폭 · 가격 칸 높이. */
  let axisSlot = $state<{ left: number; width: number; height: number } | null>(null);

  function measureAxis(): void {
    if (!interactive || !chart || !candles) {
      if (axisSlot) axisSlot = null;
      return;
    }
    const left = Math.round(chart.timeScale().width());
    const width = Math.round(candles.priceScale().width());
    const height = Math.round(chart.panes()[0]?.getHeight() ?? 0);
    if (!(width > 0 && height > 0)) {
      if (axisSlot) axisSlot = null;
      return;
    }
    if (axisSlot && axisSlot.left === left && axisSlot.width === width && axisSlot.height === height) return;
    axisSlot = { left, width, height };
  }

  $effect(() => {
    const el = axisEl;
    if (!el) return;
    let drag: AxisDrag | null = null;
    let held: { id: number; x: number; y: number; moved: number } | null = null;
    let lastTap: Tap | null = null;
    let frame = 0;
    let atY = 0;
    const paint = () => {
      frame = 0;
      if (!drag || !candles) return;
      candles.priceScale().setVisibleRange(axisDragSpan(drag, atY));
      bumpPins();
    };
    const down = (e: PointerEvent) => {
      if (held || (e.pointerType === 'mouse' && e.button !== 0)) return;
      // 기본 동작(글자 고르기 · 마우스 호환 이벤트)만 막는다 — 전파는 그대로(창 밖 누르기로 닫는 팝오버 · 겹층이 듣는다).
      e.preventDefault();
      const top = el.getBoundingClientRect().top;
      drag = candles ? beginAxisDrag(candles.priceScale().getVisibleRange(), e.clientY - top, axisSlot?.height ?? 0) : null;
      held = { id: e.pointerId, x: e.clientX, y: e.clientY, moved: 0 };
      try {
        el.setPointerCapture(e.pointerId);
      } catch {
        // 포인터가 이미 사라졌다 — 끌기를 시작하지 않는다(뗀 기록이 이 층에 오지 않을 수 있어 잡은 상태를 남기지 않는다).
        held = null;
        drag = null;
      }
    };
    // 잡기를 잃으면(창 밖 · 다른 요소가 가져감) 끌기를 끝낸다 — 잡은 상태가 남아 다음 누르기를 막지 않게.
    const lost = (e: PointerEvent) => {
      if (!held || e.pointerId !== held.id) return;
      cancelAnimationFrame(frame);
      frame = 0;
      held = null;
      drag = null;
      lastTap = null;
      readScale();
    };
    const move = (e: PointerEvent) => {
      if (!held || e.pointerId !== held.id) return;
      e.preventDefault();
      held.moved = Math.max(held.moved, Math.abs(e.clientX - held.x) + Math.abs(e.clientY - held.y));
      // 손 떨림(톡)은 범위를 바꾸지 않는다 — 톡 두 번 = 되돌리기와 섞이지 않게.
      if (!drag || held.moved < TAP_SLOP_PX) return;
      atY = e.clientY - el.getBoundingClientRect().top;
      if (!frame) frame = requestAnimationFrame(paint);
    };
    const up = (e: PointerEvent) => {
      if (!held || e.pointerId !== held.id) return;
      const moved = held.moved;
      // 잡은 상태를 먼저 비운다 — 잡기 풀기가 곧바로 lostpointercapture 를 부르는 브라우저에서도 아래 톡 판정이 그대로 가게.
      held = null;
      if (frame) {
        cancelAnimationFrame(frame);
        paint();
      }
      drag = null;
      if (el.hasPointerCapture(e.pointerId)) el.releasePointerCapture(e.pointerId);
      if (e.type === 'pointerup') {
        const tap = tapAfterRelease(lastTap, { t: e.timeStamp, x: e.clientX, y: e.clientY }, moved);
        lastTap = tap.next;
        if (tap.double) {
          setAutoScale();
          return;
        }
      } else {
        lastTap = null;
      }
      readScale();
    };
    // 휠은 손잡이 층 아래의 차트로 그대로 넘긴다(가격축 위 휠 = 가로 확대 — 층을 얹기 전과 같게).
    const wheel = (e: WheelEvent) => {
      const target = chart?.chartElement();
      if (target && !target.dispatchEvent(new WheelEvent('wheel', e))) e.preventDefault();
    };
    el.addEventListener('pointerdown', down);
    el.addEventListener('pointermove', move);
    el.addEventListener('pointerup', up);
    el.addEventListener('pointercancel', up);
    el.addEventListener('lostpointercapture', lost);
    el.addEventListener('wheel', wheel, { passive: false });
    return () => {
      cancelAnimationFrame(frame);
      el.removeEventListener('wheel', wheel);
      el.removeEventListener('pointerdown', down);
      el.removeEventListener('pointermove', move);
      el.removeEventListener('pointerup', up);
      el.removeEventListener('pointercancel', up);
      el.removeEventListener('lostpointercapture', lost);
    };
  });

  /** 주문 선을 잡는 거리(px) — 선 위아래. */
  const ORDER_GRAB = 6;
  let orderPriceLines: IPriceLine[] = [];
  let dragKey: string | null = null;

  /** 왼쪽 끝에서 이만큼 봉 안쪽에 들어오면 지난 쪽을 청한다. */
  const OLDER_EDGE = 10;
  /** 마지막 봉 종가(서버 10진 문자열 → 수) — 예산 보기의 가까운 존 고르기. */
  function lastClose(): number | null {
    const v = bars.at(-1)?.close;
    const n = v === undefined ? NaN : Number(v);
    return Number.isFinite(n) ? n : null;
  }

  /** 거래량 칸 높이(px) — 가격 칸 높이 `height` 와 따로(가격 바로 아래 작은 칸). */
  const VOLUME_PANE = 64;
  /** RSI·MACD·CVD 칸 높이(px). */
  const OSC_PANE = 92;
  let rsiSeries: ISeriesApi<'Line'> | null = null;
  let macdSeries: ISeriesApi<'Line' | 'Histogram'>[] = [];
  let cvdSeries: ISeriesApi<'Candlestick'> | null = null;
  /** v2 아래 칸 접기(이 화면만) — 접은 칸은 만들지 않고, 머리만 차트 아래 줄에 남는다(다시 펼 수 있게). */
  // 폰(시안 ChartM "차트는 단순하게"): 아래 칸 RSI · MACD · CVD 는 접힌 채 시작한다(칸 머리의 펴기 단추로 연다).
  const phoneStart = typeof window !== 'undefined' && window.matchMedia('(max-width: 760px)').matches;
  let folded = $state<{ volume: boolean; rsi: boolean; macd: boolean; cvd: boolean }>({ volume: false, rsi: phoneStart, macd: phoneStart, cvd: phoneStart });
  function fold(k: 'volume' | 'rsi' | 'macd' | 'cvd') {
    folded = { ...folded, [k]: !folded[k] };
  }
  const rsiAvail = $derived(volumePane && !!show.rsi && !!overlays?.rsi);
  const macdAvail = $derived(volumePane && !!show.macd && !!overlays?.macd);
  // 값 있는 봉이 하나도 없는 CVD 는 칸을 만들지 않는다(빈 띠에 문장 금지, 정민님 10-19) — 까닭은 지표 창 줄의 툴팁(부모 `unavailable`).
  const cvdAvail = $derived(volumePane && !!show.cvd && !!overlays?.cvd && overlays.cvd.bars.some((b) => !!b?.candle));
  const rsiOn = $derived(rsiAvail && !(v2 && folded.rsi));
  const macdOn = $derived(macdAvail && !(v2 && folded.macd));
  const cvdOn = $derived(cvdAvail && !(v2 && folded.cvd));
  const volumeOn = $derived(volumePane && !(v2 && folded.volume));
  /** v2 칸 높이 — 가격 아래 칸을 시안 비율로(거래량 · 보조 칸이 조금 더 크다). */
  const volH = $derived(v2 ? 110 : VOLUME_PANE);
  const oscH = $derived(v2 ? 112 : OSC_PANE);
  /** 가격 칸 아래 칸들의 합(거래량 + 켜진 RSI·MACD·CVD). 접은 거래량 칸은 1px(칸 순서를 지키려고 남긴다). */
  const lowerPanes = $derived((volumePane ? (volumeOn ? volH : 1) : 0) + (rsiOn ? oscH : 0) + (macdOn ? oscH : 0) + (cvdOn ? oscH : 0));
  type PaneSlots = { volume: number | null; rsi: number | null; macd: number | null; cvd: number | null };
  /** 아래 칸 이름표 자리 — 라이브러리가 실제로 그린 칸의 위 끝(px, 차트 상자 기준). 재기 전엔 null(이름표 숨김). */
  let paneTop = $state<PaneSlots>({ volume: null, rsi: null, macd: null, cvd: null });
  /** 칸 번호(가격 = 0) — 지금 만든 칸 순서. */
  let paneIndex: PaneSlots = { volume: null, rsi: null, macd: null, cvd: null };
  /** 거래량 · CVD 축 단위 — 국장 = 만 · 억, 그 밖 = K · M. */
  const krUnits = $derived(market === 'KR');
  /** CVD 값(주 수 — 정수, 부호). */
  const cvdFmt = new Intl.NumberFormat('en-US', { maximumFractionDigits: 0, signDisplay: 'exceptZero' });
  let host: HTMLDivElement;
  let box: HTMLDivElement;
  let chart: IChartApi | null = null;
  /** 가격 봉 — 증권사 모양 사용자 시리즈(`chartCandles` — 가는 몸통 · 1px 꼬리 · 봉 사이 빈칸). */
  let candles: ISeriesApi<'Custom', Time, HtsCandle | WhitespaceData<Time>, HtsCandleOptions> | null = null;
  let volume: ISeriesApi<'Custom', Time, HtsVolume | WhitespaceData<Time>> | null = null;
  let maSeries = new Map<number, ISeriesApi<'Line'>>();
  let emaSeries = new Map<number, ISeriesApi<'Line'>>();
  let bbSeries: ISeriesApi<'Line'>[] = [];
  /** 세션 VWAP · 띠 · 앵커드 VWAP 선(켜고 끌 때마다 다시 만든다 — 볼린저와 같은 방식). */
  let vwapSeries: ISeriesApi<'Line'>[] = [];
  let priceLines: IPriceLine[] = [];
  let markers: ISeriesMarkersPluginApi<Time> | null = null;
  const bands = new SessionBands();
  const zoneLayer = new ZoneBoxes();
  /** 시장구조 상자(오더블록·FVG·동일 고저) — 무채색, 존 상자와 같은 부품. */
  const structLayer = new ZoneBoxes();
  /** 지금 계획의 자리 상자 — 무채색 점선(기다리는 자리 = 강조 글자색, 손절 근거 = 경고색). */
  const planLayer = new ZoneBoxes();
  const profile = new VolumeProfile();
  /** 차트 패턴 두 선 — 무채색(관측 전용). */
  const patternLayer = new PatternLines();
  /** 셋업 상자(베이스·박스·플래그·존·범위·갭) — 무채색, 존 상자와 같은 부품. */
  const setupBoxLayer = new ZoneBoxes();
  /** 셋업 선(진입 E · 무효 X · 하드 손절 H · 위아래 · 이평) — E 는 글자색 실선, X 는 흐린 점선, H 는 경고색 점선. */
  const setupLineLayer = new SegmentLines();
  /** v2 — 가격축 알약 · 말풍선 · 사용자 그림. */
  const axisPills = new AxisPills();
  const calloutLayer = new Callouts();
  const drawLayer = new Drawings();
  /** 그리는 중인 그림의 찍은 점(v2) · 지금 손 위치(미리보기). */
  let drawPts: DrawPoint[] = [];
  let drawHover: DrawPoint | null = null;
  let palette: ReturnType<typeof colors> | null = null;
  /** 지금 그린 존 상자(호버 판정용). */
  let zoneList: ZoneDraw[] = [];
  let hoverZone = $state<ZoneDraw | null>(null);
  /** 지금 그린 구조 상자(호버 판정용). */
  let structList: StructureBox[] = [];
  let hoverStruct = $state<StructureBox | null>(null);
  const structureOn = $derived(!!(show.structure || show.orderBlocks || show.fvg));

  const digits = $derived(Math.min(decimals(bars), Math.abs(Number(bars.at(-1)?.close ?? 0)) >= 1 ? 2 : 4));
  const fmt = $derived(new Intl.NumberFormat('en-US', { minimumFractionDigits: digits, maximumFractionDigits: digits }));

  let hover = $state<number | null>(null);
  let pointerX = $state(0);
  let plotW = $state(0);
  let range = $state<{ from: number; to: number } | null>(null);
  /** 아이콘 층 자리 다시 재기 — 라이브러리가 그 틀을 그린 다음에. */
  let pinTick = $state(0);
  let pinFrame = 0;
  function bumpPins(): void {
    if (!pins || typeof requestAnimationFrame === 'undefined') return;
    cancelAnimationFrame(pinFrame);
    pinFrame = requestAnimationFrame(() => (pinTick += 1));
  }
  function pinAt(index: number, price: number | null): { x: number; y: number } | null {
    if (!chart || !candles) return null;
    const ts = chart.timeScale();
    const x = ts.logicalToCoordinate(index as Logical);
    const h = chart.panes()[0]?.getHeight() ?? 0;
    const w = ts.width();
    if (x === null || x < 0 || x > w) return null;
    if (price === null) return { x, y: h - 14 };
    const y = candles.priceToCoordinate(price);
    if (y === null || y < 4 || y > h - 4) return null;
    return { x, y };
  }
  const pinApi = $derived.by<PinApi>(() => {
    const tick = pinTick;
    void range;
    void plotW;
    return { at: pinAt, tick, width: chart?.timeScale().width() ?? 0, height: chart?.panes()[0]?.getHeight() ?? height };
  });
  let hoverLevel: string | null = null;

  function colors() {
    const s = getComputedStyle(host);
    const v = (name: string, fallback: string) => s.getPropertyValue(name).trim() || fallback;
    return {
      up: v('--up', '#ff5468'),
      down: v('--down', '#4a8dff'),
      ink: v('--ink', '#ecebe7'),
      ink2: v('--ink2', '#a8a6a1'),
      ink3: v('--ink3', '#7f7d78'),
      line: v('--line', '#232325'),
      line2: v('--line2', '#313134'),
      bg: v('--bg', '#0b0b0c'),
      s1: v('--s1', '#121213'),
      // 선·링 색(규약 ① --pt, 2026-10-12) — 진입·러너 선과 신호선. 면·글자에는 쓰지 않는다.
      accent: v('--pt', '#d97757'),
      ok: v('--ok', '#34d1a4'),
      warn: v('--warn', '#f5a524'),
      crit: v('--crit', '#ff7a45'),
      // 지지·저항 색 — 테마가 `--level-sup`/`--level-res` 를 주면 그 값, 없으면 지금까지 지지·저항 선에 쓰던 색.
      levelSup: v('--level-sup', v('--ok', '#34d1a4')),
      levelRes: v('--level-res', v('--crit', '#ff7a45')),
      mono: v('--f-mono', 'monospace'),
    };
  }

  /** 테마 토큰 색 하나(차트 선은 CSS var 를 못 받는다). */
  function cssColor(name: string, fallback: string): string {
    return getComputedStyle(host).getPropertyValue(name).trim() || fallback;
  }

  function alpha(color: string, a: number): string {
    const hex = /^#([0-9a-f]{6})$/i.exec(color);
    if (!hex) return color;
    const n = parseInt(hex[1], 16);
    return `rgba(${(n >> 16) & 255},${(n >> 8) & 255},${n & 255},${a})`;
  }

  function toneColor(c: ReturnType<typeof colors>, tone: Level['tone']): string {
    if (tone === 'near') return alpha(c.warn, 0.45);
    if (tone === 'resting') return c.ink;
    return tone === 'entry' ? c.accent : tone === 'stop' ? c.warn : tone === 'target' ? c.ok : tone === 'chase' || tone === 'ref' || tone === 'pattern' ? c.ink3 : c.ink2;
  }

  /** 오른쪽 끝 글자의 이름(봇 레벨 종류 한 마디) — 참고 · 패턴 · 추격 · 손절선 가까움은 글자 없이 선만. */
  const LEVEL_WORD: Partial<Record<Level['tone'], string>> = { entry: '진입', stop: '손절', target: '목표', avg: '평단', leg: '분할', resting: '매도 주문' };

  /** 주문 선 색 — 손절 = 위험색 · 올림 · 옮김 제안 = 강조 · 걸린 익절 = 초록 · 익절 · 무효 = 흐림 · 지정가 = 글자색. */
  function orderColor(c: ReturnType<typeof colors>, tone: OrderLine['tone']): string {
    if (tone === 'stop' || tone === 'held') return c.crit;
    if (tone === 'raise' || tone === 'tp-move') return c.accent;
    if (tone === 'tp-held') return c.ok;
    if (tone === 'tp' || tone === 'inval') return c.ink2;
    return c.ink;
  }

  /** 레벨 선 모양 — 참고 = 성긴 점선 · 패턴 = 점선 · 손절선 가까움 = 성긴 점선(흐림) · 걸린 매도 = 실선 · 나머지 = 파선. */
  function toneStyle(tone: Level['tone']): LineStyle {
    if (tone === 'ref' || tone === 'near') return LineStyle.SparseDotted;
    if (tone === 'pattern') return LineStyle.Dotted;
    if (tone === 'resting') return LineStyle.Solid;
    return LineStyle.Dashed;
  }

  /** 봉 이름표 — 일봉 "YYYY-MM-DD", 분봉 "MM.DD HH:MM". */
  function barLabel(b: Bar): string {
    return b.time ? `${b.date.slice(5, 7)}.${b.date.slice(8, 10)} ${b.time}` : b.date;
  }

  /** 봉 i 의 시각 — 일봉 = 거래일 글자, 분봉 = 서버 유닉스 초(없으면 시장 현지 벽시계를 UTC 로 본 초). 오름차순을 지킨다. */
  function axisTimes(list: readonly Bar[], ts: readonly number[] | null): Time[] {
    const out: Time[] = [];
    let prev = -Infinity;
    for (let i = 0; i < list.length; i++) {
      const b = list[i];
      if (!b.time) {
        out.push(b.date as Time);
        continue;
      }
      let t = ts?.[i];
      if (t === undefined || t === null || !Number.isFinite(t)) {
        const [y, m, d] = b.date.split('-').map(Number);
        const [hh, mm] = b.time.split(':').map(Number);
        t = Date.UTC(y, m - 1, d, hh, mm) / 1000;
      }
      // 같은 초·거꾸로 된 행은 1초 뒤로(라이브러리는 오름차순만 받는다 — 서버 행 순서는 그대로).
      if (t <= prev) t = prev + 1;
      prev = t;
      out.push(t as UTCTimestamp);
    }
    return out;
  }

  // 표시 시각은 데스크 기준 한국시간(KST) — 미장 분봉도 22:30·05:00 처럼 KST 로 읽힌다(대표님 2026-10-04).
  // `timezone`(시장 현지)은 세션 경계·거래일 판정용으로만 쓰고, 축·툴팁 글자는 KST 고정.
  const DISPLAY_ZONE = 'Asia/Seoul';
  const zone = $derived(times && times.length ? DISPLAY_ZONE : 'UTC');
  const dayFmt = $derived(new Intl.DateTimeFormat('ko-KR', { timeZone: zone, month: '2-digit', day: '2-digit' }));
  const minuteFmt = $derived(new Intl.DateTimeFormat('ko-KR', { timeZone: zone, hour: '2-digit', minute: '2-digit', hour12: false }));

  function timeText(t: Time): string {
    if (typeof t === 'string') return t;
    if (typeof t === 'number') {
      const d = new Date(t * 1000);
      return `${dayFmt.format(d)} ${minuteFmt.format(d)}`;
    }
    return `${t.year}-${String(t.month).padStart(2, '0')}-${String(t.day).padStart(2, '0')}`;
  }

  function tickText(t: Time, type: TickMarkType): string | null {
    if (typeof t !== 'number') return null;
    const d = new Date(t * 1000);
    return type === TickMarkType.Time || type === TickMarkType.TimeWithSeconds ? minuteFmt.format(d) : dayFmt.format(d);
  }

  // ── 데이터 ──
  let held: { key: string | null; times: Time[]; candles: HtsCandle[]; sessions: string } = { key: null, times: [], candles: [], sessions: '' };

  function candlePoint(b: Bar, time: Time, forming: boolean, c: ReturnType<typeof colors>): HtsCandle {
    const o = Number(b.open);
    const cl = Number(b.close);
    // `color` = 마지막 값 표지 색(상승 · 하락). 형성 중인 봉 = 속을 비운 캔들(`hollow`).
    const point: HtsCandle = { time, open: o, high: Number(b.high), low: Number(b.low), close: cl, color: cl >= o ? c.up : c.down };
    if (forming) point.hollow = true;
    return point;
  }

  /** 거래량을 모르는 봉(null)은 막대 없이 자리만 — 0 막대로 그리지 않는다. */
  function volumePoint(b: Bar, time: Time, c: ReturnType<typeof colors>): HtsVolume | WhitespaceData<Time> {
    if (b.volume === null) return { time };
    return { time, value: b.volume, color: alpha(Number(b.close) >= Number(b.open) ? c.up : c.down, 0.35) };
  }

  function sameCandle(a: HtsCandle | undefined, b: HtsCandle | undefined): boolean {
    return !!a && !!b && a.time === b.time && a.open === b.open && a.high === b.high && a.low === b.low && a.close === b.close && a.color === b.color && !!a.hollow === !!b.hollow;
  }

  function showLast(span: number) {
    if (!chart) return;
    const n = bars.length;
    const w = clampWindow(n, n, span);
    chart.timeScale().setVisibleLogicalRange({ from: w.from - 0.5, to: w.to - 0.5 + (interactive ? 2 : 0.5) });
  }

  function applyData() {
    if (!chart || !candles || !volume || !palette) return;
    const c = palette;
    const t = axisTimes(bars, times);
    const n1 = bars.length;
    const forming = (i: number) => formingLast && i === n1 - 1;
    const prev = held.candles;
    const n0 = prev.length;
    const sameView = resetKey !== null && held.key === resetKey;
    const sessionKey = sessions && sessions.length === n1 ? sessions.join() : '';
    // 실시간 한 봉: 앞 봉들이 그대로이고 마지막 봉만 바뀌었거나 한 봉이 붙었다 → 그 봉만(나머지 봉·겹침 값은 그대로).
    if (sameView && n0 > 0 && (n1 === n0 || n1 === n0 + 1) && held.times[n0 - 1] === t[n0 - 1]) {
      const before = n0 >= 2 ? candlePoint(bars[n0 - 2], t[n0 - 2], forming(n0 - 2), c) : null;
      if (!before || sameCandle(prev[n0 - 2], before)) {
        const next = prev.slice();
        for (let i = n0 - 1; i < n1; i++) {
          const point = candlePoint(bars[i], t[i], forming(i), c);
          if (i < n0 && sameCandle(prev[i], point)) continue;
          candles.update(point);
          volume.update(volumePoint(bars[i], t[i], c));
          next[i] = point;
        }
        const sessionsMoved = sessionKey !== held.sessions;
        held = { key: resetKey, times: t, candles: next, sessions: sessionKey };
        if (sessionsMoved || n1 !== n0) applyBands();
        if (n1 !== n0) applyMarkers();
        refreshPills();
        return;
      }
    }
    const next = bars.map((b, i) => candlePoint(b, t[i], forming(i), c));
    const keep = sameView ? chart.timeScale().getVisibleLogicalRange() : null;
    // Same view keeps whatever vertical range the user set (the library leaves a manual scale alone on
    // setData/update). Another view of the same instrument over a drawn one (a timeframe switch —
    // `resetKey` is market/symbol/tf/…) goes back to auto, easing from where it was (the manual range
    // too); another instrument starts anew in auto. Auto goes back on before setData so the recalculation
    // setData triggers fits the new bars.
    const intent = scaleIntent(held.key, resetKey, n0);
    const fromRange = intent === 'ease' ? candles.priceScale().getVisibleRange() : null;
    if (intent !== 'keep') {
      setAutoScale();
      // 거래량 칸 축도 끌 수 있다 — 다른 보기에서는 자동으로(RSI · MACD · CVD 칸은 applyOverlays 가 새로 만든다).
      volume.priceScale().applyOptions({ autoScale: true });
    }
    // 지난 봉을 앞에 붙였으면(같은 보기, 옛 첫 봉이 k 번째로 밀림) 보던 범위도 k 봉 뒤로 — 화면이 튀지 않게.
    const shift = sameView && n0 > 0 ? Math.max(0, t.indexOf(held.times[0])) : 0;
    candles.setData(next);
    volume.setData(bars.map((b, i) => volumePoint(b, t[i], c)));
    if (keep) chart.timeScale().setVisibleLogicalRange({ from: keep.from + shift, to: keep.to + shift });
    else showLast(initialSpan);
    held = { key: resetKey, times: t, candles: next, sessions: sessionKey };
    applyOverlays();
    applyMarkers();
    applyBands();
    if (fromRange) easeRange(fromRange);
  }

  function lineData(values: readonly (number | null)[], t: Time[]): (LineData<Time> | WhitespaceData<Time>)[] {
    return t.map((time, i) => {
      const v = values[i];
      return v === null || v === undefined || !Number.isFinite(v) ? { time } : { time, value: v };
    });
  }

  /**
   * RSI·MACD·CVD 칸 — 거래량 칸 아래에 차례로(빈 칸은 차트 라이브러리가 지운다). 켜고 끌 때마다 다시 만든다(칸 순서가 바뀌지 않게).
   * 값은 서버 계열 그대로, 기준선 70·30 은 RSI 칸의 가로선. CVD = 서버 누적 캔들 — 실측 봉은 속을 채우고, 근사 봉은 테두리만,
   * 주 · 월봉의 섞인 봉은 흐리게 채운다(근사를 실측처럼 보이지 않게, 정민님 10-18). 0 기준선은 점선.
   */
  function applyOscillators(t: Time[]) {
    if (!chart || !palette) return;
    const c = palette;
    if (rsiSeries) chart.removeSeries(rsiSeries);
    rsiSeries = null;
    for (const s of macdSeries) chart.removeSeries(s);
    macdSeries = [];
    if (cvdSeries) chart.removeSeries(cvdSeries);
    cvdSeries = null;
    let pane = volumePane ? 2 : 1;
    paneIndex = { volume: volumePane ? 1 : null, rsi: null, macd: null, cvd: null };
    // 칸 위쪽은 이름표 줄(왼쪽 위)이 차지한다 — 선 · 막대가 이름표 밑으로 들어가지 않게 축 위 여백을 둔다.
    const labelRoom = { top: 0.24, bottom: 0.06 };
    if (rsiOn && overlays?.rsi) {
      // RSI = 0–100 고정 축(정수 눈금) · 30 · 70 기준선. 마지막 값 표지는 끈다(값은 칸 이름표에 — 눈금 글자를 가리지 않게).
      rsiSeries = chart.addSeries(
        LineSeries,
        {
          color: v2 ? cssColor('--ma-5', c.ink2) : c.ink2,
          lineWidth: v2 ? 2 : 1,
          priceLineVisible: false,
          lastValueVisible: false,
          priceFormat: { type: 'custom', minMove: v2 ? 0.1 : 1, formatter: (v: number) => (v2 && !Number.isInteger(Math.round(v * 10) / 10) ? v.toFixed(1) : Math.round(v).toString()) },
          autoscaleInfoProvider: () => ({ priceRange: { minValue: 0, maxValue: 100 } }),
        },
        pane,
      );
      rsiSeries.setData(lineData(overlays.rsi.values, t));
      rsiSeries.priceScale().applyOptions({ scaleMargins: { top: 0.2, bottom: 0.04 } });
      for (const level of [70, 30]) rsiSeries.createPriceLine({ price: level, color: c.line2, lineWidth: 1, lineStyle: LineStyle.Dashed, axisLabelVisible: false, title: '' });
      paneIndex.rsi = pane;
      pane += 1;
    }
    if (macdOn && overlays?.macd) {
      const m = overlays.macd;
      const dec = oscDecimals([m.macd, m.signal_line, m.histogram], digits);
      const macdFmt = new Intl.NumberFormat('en-US', { minimumFractionDigits: dec, maximumFractionDigits: dec });
      const macdFormat = { type: 'custom' as const, minMove: 10 ** -dec, formatter: (v: number) => macdFmt.format(v) };
      const hist = chart.addSeries(HistogramSeries, { priceLineVisible: false, lastValueVisible: false, priceFormat: macdFormat }, pane);
      hist.setData(t.map((time, i) => {
        const v = m.histogram[i];
        return v === null || v === undefined || !Number.isFinite(v) ? { time } : { time, value: v, color: alpha(v >= 0 ? c.up : c.down, 0.45) };
      }));
      const line = chart.addSeries(LineSeries, { color: c.ink, lineWidth: 1, priceLineVisible: false, lastValueVisible: false, crosshairMarkerVisible: false, priceFormat: macdFormat }, pane);
      line.setData(lineData(m.macd, t));
      const sig = chart.addSeries(LineSeries, { color: c.accent, lineWidth: 1, priceLineVisible: false, lastValueVisible: false, crosshairMarkerVisible: false, priceFormat: macdFormat }, pane);
      sig.setData(lineData(m.signal_line, t));
      hist.priceScale().applyOptions({ scaleMargins: labelRoom });
      macdSeries = [hist, line, sig];
      paneIndex.macd = pane;
      pane += 1;
    }
    if (cvdOn && overlays?.cvd) {
      const cv = overlays.cvd;
      const kr = krUnits;
      cvdSeries = chart.addSeries(
        CandlestickSeries,
        { upColor: c.up, downColor: c.down, borderVisible: true, wickVisible: true, priceLineVisible: false, lastValueVisible: false, priceFormat: { type: 'custom', minMove: 1, formatter: (v: number) => compactCount(v, kr) } },
        pane,
      );
      cvdSeries.setData(
        t.map((time, i): CandlestickData<Time> | WhitespaceData<Time> => {
          const b = cv.bars[i];
          const k = b?.candle;
          if (!b || !k) return { time };
          const ink = k[3] >= k[0] ? c.up : c.down;
          const measured = b.basis === 'MEASURED' || b.basis === 'MEASURED_CUMULATIVE';
          const fill = measured ? ink : b.basis === 'MIXED' ? alpha(ink, 0.35) : alpha(ink, 0);
          return { time, open: k[0], high: k[1], low: k[2], close: k[3], color: fill, borderColor: ink, wickColor: ink };
        }),
      );
      cvdSeries.createPriceLine({ price: 0, color: c.line2, lineWidth: 1, lineStyle: LineStyle.Dashed, axisLabelVisible: false, title: '' });
      cvdSeries.priceScale().applyOptions({ scaleMargins: labelRoom });
      paneIndex.cvd = pane;
    }
    sizePanes();
  }

  /**
   * 칸 높이 — 칸마다 픽셀 높이를 늘이기 계수로 준다(가격 = `height`, 거래량 = VOLUME_PANE, 보조 = OSC_PANE). 계수는 비율이라
   * 상자 높이가 바뀌어도(칸을 켜고 끔 · 창 크기) 칸끼리의 비가 지켜진다. 예전 `setHeight` 는 그 순간의 상자 높이로 계수를 셈해,
   * 상자가 늘어난 뒤 칸이 밀려 이름표(고정 px 자리)와 어긋났다(정민님 10-19 — 거래량 막대가 RSI 이름표 칸에).
   */
  function sizePanes() {
    if (!chart) return;
    const panes = chart.panes();
    panes[0]?.setStretchFactor(height);
    for (let i = 1; i < panes.length; i++) panes[i].setStretchFactor(i === paneIndex.volume ? (volumeOn ? volH : 1) : oscH);
    volume?.applyOptions({ visible: volumeOn || !volumePane });
    measurePanes();
  }

  let measureFrame = 0;
  /** 이 차트의 표(주문 창에 오른쪽 끝을 알릴 때). */
  const plotOwner = Symbol('plot');
  /** 이름표 자리 = 그린 칸의 실제 위 끝(라이브러리가 배치를 마친 다음 틀에서 잰다). */
  function measurePanes() {
    if (typeof requestAnimationFrame === 'undefined') return;
    cancelAnimationFrame(measureFrame);
    measureFrame = requestAnimationFrame(() => {
      if (!chart || !box) return;
      const panes = chart.panes();
      const base = box.getBoundingClientRect().top;
      const topOf = (i: number | null): number | null => {
        if (i === null || !panes[i]) return null;
        const el = panes[i].getHTMLElement();
        if (el) return Math.round(el.getBoundingClientRect().top - base);
        // 요소를 못 받으면 위 칸 높이 + 구분선 1px 씩을 더한다.
        let y = 0;
        for (let k = 0; k < i; k++) y += panes[k].getHeight() + 1;
        return y;
      };
      paneTop = { volume: topOf(paneIndex.volume), rsi: topOf(paneIndex.rsi), macd: topOf(paneIndex.macd), cvd: topOf(paneIndex.cvd) };
      // 가격축 손잡이 층 자리(칸 높이 · 가격축 폭).
      measureAxis();
      bumpPins();
      // 칸 높이 · 가격축 폭이 바뀌었을 수 있다 — "자동" 단추 자리.
      if (manualScale) readScale();
    });
  }

  function applyOverlays() {
    if (!chart || !candles || !palette) return;
    const c = palette;
    const t = held.times;
    /** v2 가격축 알약 · 말풍선(이번 그리기에서 모은 것). */
    const pills: AxisPillItem[] = [];
    const calls: CalloutItem[] = [];
    const pillText = (v: number) => fmt.format(v);
    // 이동평균 — 창마다 한 선(서버 값, 창이 차기 전은 비움).
    const wantMa = show.ma && overlays ? (budget ? overlays.ma.filter((m) => m.window === 20 || m.window === 60) : overlays.ma) : [];
    for (const [w, s] of maSeries) {
      if (!wantMa.some((m) => m.window === w)) {
        chart.removeSeries(s);
        maSeries.delete(w);
      }
    }
    for (const m of wantMa) {
      let s = maSeries.get(m.window);
      if (!s) {
        s = chart.addSeries(LineSeries, { color: cssColor(`--ma-${m.window}`, c.ink2), lineWidth: v2 && m.window >= 60 ? 2 : 1, priceLineVisible: false, lastValueVisible: false, crosshairMarkerVisible: false });
        maSeries.set(m.window, s);
      }
      s.setData(lineData(m.values, t));
    }
    // 지수 이동평균 — 단순 이동평균과 같은 방식, 창마다 한 선.
    const wantEma = show.ema && overlays ? overlays.ema : [];
    for (const [w, s] of emaSeries) {
      if (!wantEma.some((m) => m.window === w)) {
        chart.removeSeries(s);
        emaSeries.delete(w);
      }
    }
    for (const m of wantEma) {
      let s = emaSeries.get(m.window);
      if (!s) {
        s = chart.addSeries(LineSeries, { color: cssColor(`--ema-${m.window}`, c.ink2), lineWidth: v2 && m.window >= 55 ? 2 : 1, priceLineVisible: false, lastValueVisible: false, crosshairMarkerVisible: false });
        emaSeries.set(m.window, s);
      }
      s.setData(lineData(m.values, t));
    }
    applyOscillators(t);
    // 볼린저 — 위·아래 점선, 가운데 가는 선.
    for (const s of bbSeries) chart.removeSeries(s);
    bbSeries = [];
    const bb = show.bollinger ? overlays?.bollinger : null;
    if (bb) {
      const add = (values: readonly (number | null)[], color: string, style: LineStyle) => {
        const s = chart!.addSeries(LineSeries, { color, lineWidth: 1, lineStyle: style, priceLineVisible: false, lastValueVisible: false, crosshairMarkerVisible: false });
        s.setData(lineData(values, t));
        bbSeries.push(s);
      };
      add(bb.upper, c.ink3, LineStyle.Dotted);
      add(bb.lower, c.ink3, LineStyle.Dotted);
      add(bb.mid, c.line2, LineStyle.Solid);
    }
    // 세션 VWAP(분봉) · 띠 · 앵커드 VWAP — 서버 계열 그대로(무채색: VWAP = 글자색 실선, 띠 = 흐린 점선, 앵커드 = 고른 봉만 강조색).
    for (const s of vwapSeries) chart.removeSeries(s);
    vwapSeries = [];
    const vline = (values: readonly (number | null)[], color: string, style: LineStyle, width: 1 | 2) => {
      const s = chart!.addSeries(LineSeries, { color, lineWidth: width, lineStyle: style, priceLineVisible: false, lastValueVisible: false, title: '', crosshairMarkerVisible: false });
      s.setData(lineData(values, t));
      vwapSeries.push(s);
    };
    const sv = overlays?.vwap?.session ?? null;
    if (show.vwap && sv) vline(sv.values, c.ink, LineStyle.Solid, 2);
    if (show.vwapBands && sv) {
      vline(sv.upper_1, c.ink3, LineStyle.Dotted, 1);
      vline(sv.lower_1, c.ink3, LineStyle.Dotted, 1);
      vline(sv.upper_2, c.ink3, LineStyle.SparseDotted, 1);
      vline(sv.lower_2, c.ink3, LineStyle.SparseDotted, 1);
    }
    if (show.avwap) {
      for (const a of overlays?.avwap ?? []) {
        if (!a.series) continue;
        const mine = a.anchor_kind === 'PICKED';
        vline(a.series, mine ? c.accent : c.ink2, mine ? LineStyle.Solid : LineStyle.Dashed, 1);
      }
    }
    // 매물대.
    const vp = show.profile ? overlays?.volume_profile : null;
    profile.set(vp?.bins ?? [], vp?.poc_index ?? null, c.ink3, c.ink2);
    // 지지·저항 존 — 서버 존을 상자로: 강도 = 진하기, 이탈 = 흐린 점선(처음 역할의 색), 역할 전환 = 점선 테두리(지금 역할의 색).
    zoneList = show.zones && overlays ? (budget ? nearestZoneDraws(zoneDraws(overlays.zones, bars), lastClose()) : zoneDraws(overlays.zones, bars)) : [];
    // 상자가 새로 그려지면 호버 판독은 다음 포인터 이동에서 다시 정한다(여기서 읽지 않는다 — 효과가 호버마다 다시 돌지 않게).
    hoverZone = null;
    zoneLayer.set(
      zoneList.flatMap((d) => {
        // 예산 보기는 무채색 띠(빨강·파랑은 가격 방향 전용 — 지지·저항을 색으로 가르지 않는다), 이름은 띠 안 말.
        const base = budget ? c.ink2 : d.kind === 'support' ? c.levelSup : d.kind === 'resistance' ? c.levelRes : d.zone.origin === 'SWING_LOW' ? c.levelSup : c.levelRes;
        const broken = d.kind === 'broken';
        const box = {
          from: d.from,
          to: d.to,
          open: d.open,
          lo: d.lo,
          hi: d.hi,
          fill: alpha(base, d.alpha),
          edge: alpha(base, broken ? 0.3 : Math.min(0.85, d.alpha * 3)),
          dashed: broken || d.zone.state === 'FLIPPED',
          label: d.label,
          ink: alpha(base, broken ? 0.55 : 0.9),
        };
        if (!v2 || broken) return [box];
        // v2 — 여러 겹 반투명(시안): 같은 구간을 안쪽으로 두 번 좁혀 겹쳐 칠한다(가운데가 진해진다). 값은 서버 lo · hi 그대로.
        const w = d.hi - d.lo;
        const inner = (k: number) => ({ ...box, lo: d.lo + w * 0.2 * k, hi: d.hi - w * 0.2 * k, edge: 'rgba(0,0,0,0)', label: '', fill: alpha(base, d.alpha * 0.8) });
        return [box, inner(1), inner(2)];
      }),
      `10px ${c.mono}`,
      interactive,
    );
    // 시장구조 상자 — 무채색(관측 전용): 오더블록 = 실선 테두리, FVG·동일 고저 = 점선. 방향은 이름표 화살표로.
    structList = overlays ? structureBoxes(overlays.structure, bars, { events: show.structure, orderBlocks: show.orderBlocks, fvg: show.fvg }) : [];
    hoverStruct = null;
    structLayer.set(
      structList.map((b) => ({
        from: b.from,
        to: b.to,
        open: b.open,
        lo: b.lo,
        hi: b.hi,
        fill: b.kind === 'eq' ? 'rgba(0,0,0,0)' : alpha(c.ink2, b.kind === 'ob' ? 0.08 : 0.05),
        edge: alpha(c.ink2, b.kind === 'ob' ? 0.45 : 0.35),
        dashed: b.dashed,
        label: b.label,
        ink: alpha(c.ink2, 0.8),
      })),
      `10px ${c.mono}`,
      interactive,
    );
    // 차트 패턴 — 형성 구간 음영·실선, 형성 뒤 점선 연장(이탈 = 진하게, 소멸 = 흐리게).
    const pdraws = show.patterns && overlays ? patternDraws(overlays.patterns, bars) : [];
    // v2 패턴 색 = 시안의 삼각수렴 황색(면은 옅게) — 강조 1색(클레이)과 상승·하락 색을 피한다.
    const patInk = v2 ? cssColor('--warn', c.warn) : c.ink2;
    patternLayer.set(
      pdraws.map((d) => {
        const strong = d.pattern.state === 'BROKEN_UP' || d.pattern.state === 'BROKEN_DOWN';
        const faint = d.pattern.state === 'EXPIRED';
        return {
          upper: d.upper,
          lower: d.lower,
          fill: alpha(patInk, faint ? 0.03 : v2 ? 0.1 : 0.07),
          edge: alpha(patInk, faint ? 0.35 : strong ? 0.85 : v2 ? 0.8 : 0.6),
          label: d.label,
          ink: alpha(c.ink2, faint ? 0.55 : 0.9),
        };
      }),
      `10px ${c.mono}`,
      interactive && !v2,
    );
    // v2 — 패턴 이름(사전 말 · 상태)은 말풍선으로: 형성 점의 아래 선 밑(봉을 피해서).
    if (v2) {
      for (const d of pdraws) {
        const at = d.lower[1];
        if (!pins) calls.push({ key: `pat:${d.pattern.code}:${at.index}`, index: Math.round((d.lower[0].index + at.index) / 2), price: (d.lower[0].level + at.level) / 2, side: 'down', text: patternLabel(d.pattern), fill: c.bg, ink: c.ink, edge: c.line2, priority: 1, plain: true });
      }
    }
    // 셋업(STR-31, 정민님 10-19 시안) — 서버 상자·선·피벗을 그 자리에. 고른 셋업(`setupFocus`)이 있으면 그 셋업만 그린다
    // (셋업 줄을 고르면 도형이 바뀐다): 영역 = 옅은 강조 면(테두리 없음), E = 강조 실선, X = 잉크 점선, H = 경고 잔점선, 피벗 = 동그라미를
    // 이은 선, 이름표 = 가격축 오른쪽 끝(아래 축 표지). 고른 셋업이 없으면(미니 차트) 모두 — 무효·만료는 흐리게.
    const sdAll = show.setups && overlays ? setupDraws(overlays.setups, bars) : { boxes: [], lines: [], pivots: [] };
    const mine = (x: { item: Parameters<typeof focused>[0] }) => setupFocus === null || focused(x.item, setupFocus);
    const sd = { boxes: sdAll.boxes.filter(mine), lines: sdAll.lines.filter(mine), pivots: sdAll.pivots.filter(mine) };
    const axisTags = setupFocus !== null;
    // v2 — 고른 셋업의 E~H 옅은 띠(형성 봉부터 오른쪽 끝까지 · 시안 시나리오 띠) + 셋업 이름 말풍선(피벗 또는 상자 가운데).
    const bandBoxes: ZoneBoxPaint[] = [];
    if (v2 && show.setups && overlays?.setups?.items) {
      const index = new Map(bars.map((b, i) => [b.time ? `${b.date} ${b.time}` : b.date, i]));
      const items = overlays.setups.items.filter((it) => setupFocus === null || focused(it, setupFocus));
      for (const it of items) {
        const from = it.formed_at ? index.get(it.formed_at) : undefined;
        if (setupFocus !== null && from !== undefined && it.entry !== null && it.hard_stop !== null && Number.isFinite(it.entry) && Number.isFinite(it.hard_stop)) {
          bandBoxes.push({ from, to: bars.length - 1, open: true, lo: Math.min(it.entry, it.hard_stop), hi: Math.max(it.entry, it.hard_stop), fill: alpha(c.accent, 0.07), edge: 'rgba(0,0,0,0)', dashed: false, label: '', ink: c.accent });
        }
        const pv = sd.pivots.filter((p) => p.item === it).sort((a, b) => a.price - b.price)[0];
        const bx = sd.boxes.find((b) => b.item === it);
        const anchor = pv ? { index: pv.index, price: pv.price } : bx ? { index: Math.round((bx.from + bx.to) / 2), price: bx.lo } : from !== undefined ? { index: from, price: Number(bars[from]?.low) } : null;
        if (!anchor || !Number.isFinite(anchor.price)) continue;
        const text = `${setupName(it)}${it.entry !== null && Number.isFinite(it.entry) ? ` · ${SETUP_WORD.E} ${priceText(String(it.entry))}` : ''}`;
        // 아이콘 층(pins)이 있으면 셋업 이름은 깃발 아이콘의 팝오버가 말한다 — 차트 위 이름 상자를 그리지 않는다(정민님 10-25 "상자 말고 아이콘").
        if (!pins) calls.push({ key: `setup:${itemKey(it)}`, index: anchor.index, price: anchor.price, side: 'down', text, fill: c.bg, ink: dimmed(it, setupFocus) ? c.ink3 : c.ink, edge: alpha(c.accent, 0.6), priority: 0.5, plain: true });
      }
    }
    setupBoxLayer.set(
      [...bandBoxes, ...sd.boxes.map((b) => {
        const dim = dimmed(b.item, setupFocus);
        return {
          from: b.from,
          to: b.to,
          open: false,
          lo: b.lo,
          hi: b.hi,
          fill: alpha(c.accent, dim ? 0.05 : 0.1),
          edge: 'rgba(0,0,0,0)',
          dashed: false,
          label: '',
          ink: alpha(c.ink2, 0.8),
        };
      })],
      `10px ${c.mono}`,
      interactive,
    );
    const SETUP_LINE: Partial<Record<string, { color: string; dash: number[]; width: number }>> = {
      ENTRY: { color: c.accent, dash: [], width: 1.5 },
      INVALIDATION: { color: c.ink2, dash: [5, 4], width: 1 },
      HARD_STOP: { color: c.warn, dash: [2, 3], width: 1 },
    };
    // 피벗을 봉 순서로 이은 선(셋업마다) — 서버 피벗 점 그대로.
    const pivotRuns = new Map<unknown, typeof sd.pivots>();
    for (const pv of sd.pivots) pivotRuns.set(pv.item, [...(pivotRuns.get(pv.item) ?? []), pv]);
    const pivotLinks = [...pivotRuns.values()].flatMap((run) => {
      const sorted = [...run].sort((x, y) => x.index - y.index);
      return sorted.slice(1).map((pv, i) => {
        const dim = dimmed(pv.item, setupFocus);
        return { from: { index: sorted[i].index, level: sorted[i].price }, to: { index: pv.index, level: pv.price }, extend: false, color: alpha(c.accent, dim ? 0.25 : 0.6), dashed: false, width: 1, label: null, ink: c.accent };
      });
    });
    setupLineLayer.set(
      [
        ...sd.lines.map((l) => {
          const dim = dimmed(l.item, setupFocus);
          const st = SETUP_LINE[l.role];
          const base = st?.color ?? (l.role === 'MA' || l.role === 'FIB' ? c.ink3 : c.ink2);
          // E/X/H 이름표는 가격축 표지로(한 사실 한 곳) — 고른 셋업이 없을 때만 선 끝에.
          const tagged = st !== undefined && axisTags;
          return {
            from: l.from,
            to: l.to,
            extend: l.extend && !dim,
            color: alpha(base, dim ? 0.35 : 0.95),
            dashed: st ? st.dash.length > 0 : l.role === 'MA' || l.role === 'FIB',
            ...(st ? { dash: st.dash } : {}),
            width: st?.width ?? 1,
            label: dim || tagged ? null : l.label,
            ink: alpha(base, 0.9),
          };
        }),
        ...pivotLinks,
      ],
      `10px ${c.mono}`,
      interactive,
      sd.pivots.map((pv) => ({ index: pv.index, level: pv.price, radius: 3, fill: c.s1, stroke: alpha(c.accent, dimmed(pv.item, setupFocus) ? 0.4 : 1) })),
    );
    // 지금 계획의 자리 — 서버 상자 그대로, 생긴 봉부터 현재까지 점선 테두리. 러너 지지 존은 실선(러너가 쓰는 값).
    planLayer.set(
      planZones.map((z) => {
        const runner = z.tone === 'runner';
        const ink = z.tone === 'stop' ? c.warn : runner ? c.accent : c.ink;
        return {
          from: Math.max(0, Math.min(z.from, bars.length - 1)),
          to: bars.length - 1,
          open: true,
          lo: z.lo,
          hi: z.hi,
          fill: alpha(ink, runner ? 0.07 : 0.04),
          edge: alpha(ink, runner ? 0.8 : 0.6),
          dashed: !runner,
          label: z.label,
          ink: alpha(ink, 0.85),
        };
      }),
      `10px ${c.mono}`,
      interactive,
    );
    // 수평선 — 스윙 지지·저항(옛 단일 선), 52주 고저, 서버 레벨.
    for (const l of priceLines) candles.removePriceLine(l);
    priceLines = [];
    // 가격축 표지는 현재가와 고른 시나리오(E/X/H)만(정민님 10-25: 지표 값 상자가 축을 덮어 현재가가 안 보였다) — 레벨은 선만 긋고 이름은 마우스를 올린 판독 줄에서.
    const line = (price: string | null, color: string, style: LineStyle) => {
      const p = Number(price);
      if (price === null || !Number.isFinite(p)) return;
      priceLines.push(candles!.createPriceLine({ price: p, color, lineWidth: 1, lineStyle: style, axisLabelVisible: false, title: '' }));
    };
    const sw = show.swings ? overlays?.swings : null;
    if (sw) {
      line(sw.support, c.levelSup, LineStyle.Dashed);
      line(sw.resistance, c.levelRes, LineStyle.Dashed);
    }
    const r52 = show.range ? overlays?.range_52w : null;
    if (r52) {
      line(r52.high, c.ink2, LineStyle.SparseDotted);
      line(r52.low, c.ink2, LineStyle.SparseDotted);
    }
    // 예산 보기: 축 표지는 봇 레벨(진입·손절·목표·평단)만 — 참고·패턴·다리·추격 선은 선만(이름은 마우스를 올린 판독 줄에서).
    // 손절선 가까움(near)은 흐린 표지라 축 표지를 달지 않는다(이름은 마우스를 올린 판독 줄에서).
    // v2 — 참고 · 패턴 · 다리 · 추격 레벨도 이름 알약(흐린 면)을 단다: 선만 남으면 무엇인지 알 수 없다.
    for (const l of levels) line(l.price, toneColor(c, l.tone), toneStyle(l.tone));
    // v2 — 봇 레벨(진입 · 손절 · 목표 · 평단 · 2·3차 · 걸린 매도)은 오른쪽 끝에 이름 · 값 글자(상자 없음, 시안 ChartPC 오른쪽 여백 글자).
    // 이름은 종류 한 마디(진입 · 손절 · 목표 · 평단 · 분할 · 매도 주문) — 긴 출처 이름은 선에 마우스를 올린 판독 줄에서.
    if (textAxis) {
      const seen = new Set<string>();
      for (const l of levels) {
        const v = Number(l.price);
        const word = LEVEL_WORD[l.tone];
        if (!Number.isFinite(v) || !word || seen.has(`${word}:${v}`)) continue;
        seen.add(`${word}:${v}`);
        const color = toneColor(c, l.tone);
        pills.push({ key: `level:${l.key}`, price: v, value: pillText(v), name: word, fill: color, ink: color });
      }
    }
    // 고른 셋업의 진입 · 무효 · 손절 이름표 — 가격축 오른쪽 끝(`진입 28,950`). 선은 위 셋업 선이 그리므로 축 표지만.
    if (axisTags && interactive) {
      const it = overlays?.setups?.items?.find((x) => focused(x, setupFocus));
      if (it) {
        const tag = (v: number | null, color: string, name: 'E' | 'X' | 'H') => {
          if (v === null || !Number.isFinite(v)) return;
          if (textAxis) {
            pills.push({ key: `setup:${name}`, price: v, value: pillText(v), name: SETUP_WORD[name], fill: color, ink: color });
            return;
          }
          priceLines.push(candles!.createPriceLine({ price: v, color, lineWidth: 1, lineVisible: false, axisLabelVisible: true, axisLabelColor: color, axisLabelTextColor: '#ffffff', title: SETUP_WORD[name] }));
        };
        tag(it.entry, c.accent, 'E');
        tag(it.invalidation, c.ink2, 'X');
        tag(it.hard_stop, c.warn, 'H');
      }
    }
    if (textAxis) {
      basePills = pills;
      refreshPills();
    }
    if (v2) {
      const sans = cssColor('--f-sans', 'sans-serif');
      calloutLayer.set([...calls, ...callouts], bars.map((b) => Number(b.high)), bars.map((b) => Number(b.low)), `500 13px ${sans}`, c.line2, (w, m) => axisPills.nameRects(w, m));
    }
  }

  /**
   * 가격축을 상자 없는 글자로(정민님 10-25 "축에 상자 가격표 없이") — 손으로 다루는 차트 전부(종목 차트 · 차트 크게). 작은 미리보기
   * 차트(interactive 아님)는 라이브러리 마지막 값 표지 그대로.
   */
  const textAxis = $derived(v2 || interactive);

  /** v2 — 이평 · 레벨 알약(겹침 값이 바뀔 때 모은 것) + 현재가 알약(실시간 봉마다 · 남은 시간이 바뀔 때마다). */
  let basePills: AxisPillItem[] = [];
  function refreshPills() {
    if (!textAxis || !palette) return;
    const c = palette;
    const last = bars.at(-1);
    const prev = bars.at(-2);
    const out = [...basePills];
    // 주문 창의 선(끄는 지정가 · 손절 · 익절)도 축 상자 대신 같은 글자로.
    for (const l of orderLines) out.push({ key: `order:${l.key}`, price: l.price, value: fmt.format(l.price), name: l.title, fill: orderColor(c, l.tone), ink: orderColor(c, l.tone) });
    const close = Number(last?.close);
    if (last && Number.isFinite(close)) {
      const up = prev ? close >= Number(prev.close) : close >= Number(last.open);
      out.push({ key: 'last', price: close, value: fmt.format(close), name: null, fill: up ? c.up : c.down, ink: up ? c.up : c.down, sub: countdown, main: true });
      candles?.applyOptions({ priceLineColor: up ? c.up : c.down });
    }
    const sans = cssColor('--f-sans', 'sans-serif');
    axisPills.set(out, `12px ${c.mono}`, `12px ${sans}`, c.bg);
  }

  /** v2 — 저장된 그림 + 그리는 중인 그림(미리보기)을 지금 봉 번호로 옮겨 그린다. 이 봉 단위에 없는 시각은 가장 가까운 봉. */
  /** 마지막으로 그림 칸에 그린 것이 있었나 — 그림이 없고 그릴 것도 없으면 실시간 봉마다 다시 그리지 않는다. */
  let drewAny = false;
  function applyDrawings() {
    if (!v2 || !palette) return;
    const busy = drawings.length > 0 || (tool !== 'cross' && drawPts.length > 0);
    if (!busy && !drewAny) return;
    const c = palette;
    const dates = bars.map((b) => b.date);
    const ts = times && times.length === bars.length ? times : null;
    const paint = (d: { id: string; kind: Drawing['kind']; pts: readonly DrawPoint[]; text?: string }, preview: boolean): DrawingPaint | null => {
      const pts: { index: number; price: number }[] = [];
      for (const p of d.pts) {
        const i = pointIndex(p, dates, ts);
        if (i === null) return null;
        pts.push({ index: i, price: p.p });
      }
      return { id: d.id, kind: d.kind, pts, ...(d.text ? { text: d.text } : {}), ...(preview ? { preview: true } : {}) };
    };
    const list = drawingsHidden ? [] : drawings.flatMap((d) => paint(d, false) ?? []);
    if (tool !== 'cross' && drawPts.length && drawHover) {
      const pts = [...drawPts, drawHover];
      if (pts.length === TOOL_POINTS[tool]) {
        const pv = paint({ id: 'preview', kind: tool, pts }, true);
        if (pv) list.push(pv);
      }
    }
    const sans = cssColor('--f-sans', 'sans-serif');
    drawLayer.set(list, c.ink, c.accent, `13px ${sans}`, `11px ${c.mono}`, (p) => fmt.format(p));
    drewAny = list.length > 0;
  }

  $effect(() => {
    void [drawings, drawingsHidden, bars, times];
    applyDrawings();
  });

  let toolWas: DrawTool = 'cross';
  $effect(() => {
    if (tool === toolWas) return;
    toolWas = tool;
    drawPts = [];
    drawHover = null;
    applyDrawings();
  });

  $effect(() => {
    void countdown;
    refreshPills();
  });

  function applyMarkers() {
    bumpPins();
    if (!candles || !palette) return;
    const c = palette;
    const t = held.times;
    const out: SeriesMarker<Time>[] = [];
    // 공시 핀 — 그 거래일의 첫 봉 위.
    const firstOfDate = new Map<string, number>();
    bars.forEach((b, i) => {
      if (!firstOfDate.has(b.date)) firstOfDate.set(b.date, i);
    });
    // 같은 날 공시가 여럿이면 핀 하나 + 건수(핀이 봉 위로 기둥처럼 쌓여 차트를 가리지 않게) — 누르면 그날 첫 공시.
    const byDate = new Map<string, { id: string; n: number; hard: boolean }>();
    for (const m of marks) {
      const seen = byDate.get(m.date);
      if (seen) {
        seen.n += 1;
        seen.hard ||= m.hard === true;
      } else byDate.set(m.date, { id: m.id, n: 1, hard: m.hard === true });
    }
    for (const [date, g] of byDate) {
      if (pins) break;
      const i = firstOfDate.get(date);
      if (i !== undefined) out.push({ time: t[i], position: 'aboveBar', shape: 'arrowDown', color: g.hard ? c.warn : c.accent, size: 1, id: `mark:${g.id}`, ...(g.n > 1 ? { text: String(g.n) } : {}) });
    }
    // 확정 스윙 고저 — 서버 봉 이름표(일봉 "YYYY-MM-DD" · 분봉 "YYYY-MM-DD HH:MM")로 붙인다.
    const sw = show.swings ? overlays?.swings : null;
    if (sw?.pivots) {
      const index = new Map(bars.map((b, i) => [b.time ? `${b.date} ${b.time}` : b.date, i]));
      for (const p of sw.pivots) {
        const i = p.date === null ? undefined : index.get(p.date);
        if (i === undefined) continue;
        out.push(
          p.kind === 'HIGH'
            ? { time: t[i], position: 'aboveBar', shape: 'arrowDown', color: c.ink2, size: 0.6 }
            : { time: t[i], position: 'belowBar', shape: 'arrowUp', color: c.ink2, size: 0.6 },
        );
      }
    }
    // 시장구조 표식(관측 전용) — 상승 쪽 봉 아래 ▲, 하락 쪽 봉 위 ▼, 스윙 깊이 BOS/CHoCH 는 크게.
    if (show.structure && overlays?.structure) {
      for (const m of structureMarks(overlays.structure, bars)) {
        // 아이콘 층이 있으면 BOS · CHoCH 는 꺾쇠 아이콘이 말한다(스윕 · 추세선 돌파만 표식).
        if (pins && (m.text === 'BOS' || m.text === 'CHoCH')) continue;
        out.push({
          time: t[m.index],
          position: m.above ? 'aboveBar' : 'belowBar',
          shape: m.above ? 'arrowDown' : 'arrowUp',
          color: m.strong ? c.ink : c.ink3,
          size: m.strong ? 0.8 : 0.5,
          text: m.text,
        });
      }
    }
    // 차트 패턴 이탈(관측 전용) — 위로 이탈 = 봉 아래 ▲, 아래로 이탈 = 봉 위 ▼.
    if (show.patterns && overlays?.patterns && !pins) {
      for (const m of patternMarks(overlays.patterns, bars)) {
        out.push({
          time: t[m.index],
          position: m.above ? 'aboveBar' : 'belowBar',
          shape: m.above ? 'arrowDown' : 'arrowUp',
          color: c.ink,
          size: 0.8,
          text: m.text,
        });
      }
    }
    // 셋업 형성 봉(서버 `formed_at`) — 봉 아래 작은 삼각형(정민님 10-19 시안). 피벗 동그라미 · 이은 선은 셋업 선 칸이 그린다.
    if (show.setups && overlays?.setups?.items && !pins) {
      const index = new Map(bars.map((b, i) => [b.time ? `${b.date} ${b.time}` : b.date, i]));
      for (const it of overlays.setups.items) {
        if (setupFocus !== null && !focused(it, setupFocus)) continue;
        const i = it.formed_at ? index.get(it.formed_at) : undefined;
        if (i === undefined) continue;
        out.push({ time: t[i], position: 'belowBar', shape: 'arrowUp', color: alpha(c.accent, dimmed(it, setupFocus) ? 0.4 : 1), size: 0.6 });
      }
    }
    // 가격 기준 단절(서버 `cuts`) — 그 뒤 첫 봉 위 경고색 사각 + "단절". 이 앞뒤 가격은 한 기준으로 이어지지 않는다.
    for (const m of cutMarks(cuts, bars, times && times.length === bars.length ? times : null)) {
      out.push({ time: t[m.index], position: 'aboveBar', shape: 'square', color: c.warn, size: 0.7, text: '단절', id: `cut:${m.date}` });
    }
    // 큰 하루 변동(서버 `break_marks`) — `검증 대기` = 경고색 원, 검증된 것 = 흐린 원. 데이터 오류는 위 `단절` 표식이 같은 자리에 있다.
    for (const p of breakPlaces(breakMarks, bars, times && times.length === bars.length ? times : null)) {
      if (p.mark.status === 'VERIFIED_DATA_ERROR') continue;
      const pending = p.mark.status === 'PENDING_VERIFICATION';
      out.push({
        time: t[p.index],
        position: 'belowBar',
        shape: 'circle',
        color: pending ? c.warn : c.ink3,
        size: 0.6,
        text: BREAK_LABEL[p.mark.status] ?? p.mark.status,
        id: `break:${p.mark.trade_date}`,
      });
    }
    out.sort((a, b) => (held.times.indexOf(a.time) - held.times.indexOf(b.time)));
    if (!markers) markers = createSeriesMarkers(candles, out);
    else markers.setMarkers(out);
  }

  function applyBands() {
    if (!palette) return;
    const c = palette;
    const runs = sessions && sessions.length === bars.length ? extendedRuns(sessions) : [];
    bands.set(
      runs,
      // 장외 세션 띠 = 무채색 면(규약 ①: 신호색·클레이는 넓은 면에 쓰지 않는다 — 세션 이름은 띠 라벨이 가진다).
      { PRE: alpha(c.ink3, 0.07), AFTER: alpha(c.ink3, 0.07), DAY: alpha(c.ink3, 0.11) },
      interactive ? { PRE: SESSION_LABEL.PRE, AFTER: SESSION_LABEL.AFTER, DAY: SESSION_LABEL.DAY } : {},
      c.ink3,
      `10px ${c.mono}`,
    );
  }

  // ── 판독줄 · 툴팁 · 레벨 강조 · 핀 누름 ──
  function onCrosshair(param: MouseEventParams<Time>) {
    if (!param.point || param.logical === undefined || param.logical === null) {
      hover = null;
      hoverZone = null;
      hoverStruct = null;
      if (hoverLevel !== null) {
        hoverLevel = null;
        onlevel?.(null);
      }
      return;
    }
    const i = Math.round(param.logical);
    hover = i >= 0 && i < bars.length ? i : null;
    pointerX = param.point.x;
    if (v2 && tool !== 'cross' && drawPts.length) {
      drawHover = drawPoint(param);
      applyDrawings();
    }
    if ((zoneList.length || structList.length) && candles) {
      const p = candles.coordinateToPrice(param.point.y);
      hoverZone = p === null || !zoneList.length ? null : zoneAt(zoneList, i, p);
      hoverStruct = p === null || !structList.length ? null : structureAt(structList, i, p);
    } else {
      hoverZone = null;
      hoverStruct = null;
    }
    if (onlevel && candles) {
      const y = param.point.y;
      const near = levels.find((l) => {
        const ly = candles!.priceToCoordinate(Number(l.price));
        return ly !== null && Math.abs(ly - y) <= 4;
      })?.key ?? null;
      if (near !== hoverLevel) {
        hoverLevel = near;
        onlevel(near);
      }
    }
  }

  /** 손 위치 → 그림 점(v2) — 봉 번호는 가장 가까운 봉, 가격은 손 아래(자석이면 그 봉 시 · 고 · 저 · 종 중 가까운 값). */
  function drawPoint(param: MouseEventParams<Time>): DrawPoint | null {
    if (!candles || !param.point || param.logical === undefined || param.logical === null) return null;
    const i = Math.max(0, Math.min(bars.length - 1, Math.round(param.logical)));
    const bar = bars[i];
    const raw = candles.coordinateToPrice(param.point.y);
    if (!bar || raw === null || !Number.isFinite(raw)) return null;
    return { d: bar.date, ts: times && times.length === bars.length ? (times[i] ?? null) : null, p: magnet ? snapPrice(raw, bar) : raw };
  }

  function onClick(param: MouseEventParams<Time>) {
    if (param.logical === undefined || param.logical === null) return;
    if (v2 && tool !== 'cross') {
      const pt = drawPoint(param);
      if (!pt) return;
      drawPts = [...drawPts, pt];
      if (drawPts.length >= TOOL_POINTS[tool]) {
        let text: string | undefined;
        if (tool === 'text') {
          const typed = typeof window !== 'undefined' ? window.prompt('차트에 적을 글자') : null;
          if (!typed || !typed.trim()) {
            drawPts = [];
            applyDrawings();
            return;
          }
          text = typed.trim();
        }
        const done: Drawing = { id: `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`, kind: tool, pts: drawPts, ...(text ? { text } : {}) };
        drawPts = [];
        drawHover = null;
        ondrawing?.(done);
      }
      applyDrawings();
      return;
    }
    const i = Math.round(param.logical);
    const bar = bars[i];
    if (!bar) return;
    if (picking && onpick) {
      onpick(i);
      return;
    }
    const checked = breakAt.get(i)?.find((m) => m.verdict?.evidence_url);
    if (checked && onbreak) {
      onbreak(checked);
      return;
    }
    if (!onmark) return;
    const hit = marks.find((m) => m.date === bar.date);
    if (hit) onmark(hit.id);
  }

  function onRange() {
    const r = chart?.timeScale().getVisibleLogicalRange();
    range = r ? { from: r.from, to: r.to } : null;
    bumpPins();
    if (r && onolder && bars.length && r.from < OLDER_EDGE) onolder();
  }

  onMount(() => {
    palette = colors();
    const c = palette;
    chart = createChart(box, {
      autoSize: true,
      layout: {
        background: { type: ColorType.Solid, color: 'transparent' },
        textColor: c.ink3,
        fontFamily: c.mono,
        fontSize: 12,
        // 작업 차트(아래 칸 있음)는 로고 대신 출처 툴팁에 'TradingView Lightweight Charts' 표기(부모 ChartPanel) — 미니 차트는 로고 그대로.
        attributionLogo: !volumePane,
        panes: { separatorColor: c.line2, separatorHoverColor: c.line2, enableResize: false },
      },
      // 증권사 차트처럼 가로 · 세로 1px 격자(라이브러리가 장치 픽셀에 맞춰 긋는다).
      grid: { vertLines: { color: c.line }, horzLines: { color: c.line } },
      rightPriceScale: { borderVisible: false, scaleMargins: { top: 0.06, bottom: volumePane ? 0.04 : interactive ? 0.2 : 0.22 } },
      timeScale: {
        borderVisible: false,
        timeVisible: true,
        secondsVisible: false,
        rightOffset: interactive ? 2 : 0,
        minBarSpacing: 0.3,
        tickMarkFormatter: (t: Time, type: TickMarkType) => tickText(t, type),
      },
      crosshair: interactive
        ? {
            mode: CrosshairMode.Normal,
            vertLine: { color: c.ink3, style: LineStyle.Dashed, labelVisible: false },
            horzLine: { color: c.ink3, style: LineStyle.Dashed, labelBackgroundColor: c.ink2 },
          }
        : { mode: CrosshairMode.Hidden },
      ...handling(interactive),
      kineticScroll: { touch: true, mouse: false },
      // 가격 글자는 시리즈마다(`priceFormat`) — 차트 전체 `priceFormatter` 는 거래량 · RSI 칸 축까지 가격 자릿수로 덮었다(10-19).
      localization: {
        locale: 'ko-KR',
        timeFormatter: (t: Time) => timeText(t),
      },
    });
    candles = chart.addCustomSeries(new HtsCandleSeries(), {
      upColor: c.up,
      downColor: c.down,
      upHollowFill: alpha(c.up, 0.12),
      downHollowFill: alpha(c.down, 0.12),
      priceLineVisible: true,
      priceLineStyle: v2 ? LineStyle.Dotted : LineStyle.Dashed,
      priceLineColor: c.ink2,
      lastValueVisible: !textAxis,
    });
    candles.attachPrimitive(bands);
    candles.attachPrimitive(zoneLayer);
    candles.attachPrimitive(structLayer);
    candles.attachPrimitive(planLayer);
    candles.attachPrimitive(patternLayer);
    candles.attachPrimitive(setupBoxLayer);
    candles.attachPrimitive(setupLineLayer);
    candles.attachPrimitive(profile);
    if (v2) {
      candles.attachPrimitive(calloutLayer);
      candles.attachPrimitive(drawLayer);
    }
    if (textAxis) candles.attachPrimitive(axisPills);
    if (volumePane) {
      // 거래량 = 가격 아래 별도 칸(트레이딩뷰처럼) — 오른쪽 축에 거래량 눈금.
      // 축 = 짧은 정수 단위(2억 · 200M), 소수 없음. 위 여백 = 칸 이름표 줄.
      volume = chart.addCustomSeries(
        new HtsVolumeSeries(),
        { priceFormat: { type: 'custom', minMove: 1, formatter: (v: number) => compactCount(v, krUnits) }, lastValueVisible: false, priceLineVisible: false },
        1,
      );
      volume.priceScale().applyOptions({ scaleMargins: { top: 0.28, bottom: 0 } });
      paneIndex.volume = 1;
      sizePanes();
    } else {
      volume = chart.addCustomSeries(new HtsVolumeSeries(), { priceScaleId: 'vol', priceFormat: { type: 'volume' }, lastValueVisible: false, priceLineVisible: false });
      chart.priceScale('vol').applyOptions({ scaleMargins: { top: interactive ? 0.84 : 0.86, bottom: 0 }, visible: false });
    }
    chart.subscribeCrosshairMove(onCrosshair);
    chart.subscribeClick(onClick);
    chart.timeScale().subscribeVisibleLogicalRangeChange(onRange);
    // 가격축 폭은 상자 크기가 아니라 축 글자 폭으로 바뀐다 — 그림 칸 폭이 바뀌면(= 가격축 폭이 바뀜) 손잡이 층 자리를 다시 잰다.
    const onPlotSize = () => measurePanes();
    chart.timeScale().subscribeSizeChange(onPlotSize);
    const ro = new ResizeObserver((entries) => {
      plotW = Math.floor(entries[0].contentRect.width);
      measurePanes();
      onplotright?.(plotOwner, Math.round(box.getBoundingClientRect().right));
    });
    ro.observe(box);
    const local = (e: MouseEvent) => {
      const r = box.getBoundingClientRect();
      return { x: e.clientX - r.left, y: e.clientY - r.top };
    };
    /** 그림 칸 오른쪽 끝(px) — 그 오른쪽은 가격축. */
    const plotRight = () => chart?.timeScale().width() ?? 0;
    // 두 번 누르기 = 처음 범위(마지막 initialSpan 봉). 가격 칸 가격축 위의 두 번 누르기는 손잡이 층이 받아 세로 범위만 자동으로 — 가로 보기는 그대로.
    const reset = (e: MouseEvent) => {
      if (interactive && local(e).x < plotRight()) showLast(initialSpan);
    };
    box.addEventListener('dblclick', reset);
    // 손을 떼면 세로 범위가 자동인지 다시 읽는다("자동" 단추). 라이브러리가 축 끌기 · 두 번 누르기를 처리한 다음 틀에서.
    let scaleFrame = 0;
    const afterGesture = () => {
      cancelAnimationFrame(scaleFrame);
      scaleFrame = requestAnimationFrame(readScale);
    };
    // 주문 선 끌기(§9-6 D8 가) — 손 가까이(ORDER_GRAB) 선이 있으면 차트의 끌기보다 먼저 잡는다(캡처 단계). 그림 칸 안에서만:
    // 가격축 위의 손은 선과 같은 높이여도 축 끌기다(10-21 — 지정가 선이 지금가에 붙어 있어 가격축 끌기를 가로챘다).
    const nearLine = (p: { x: number; y: number }): string | null => {
      if (!chart || !candles || !onorderline || !orderLines.length) return null;
      const s = candles;
      return orderLineAt(
        orderLines.map((l) => ({ key: l.key, y: s.priceToCoordinate(l.price) })),
        p.x,
        p.y,
        plotRight(),
        chart.panes()[0]?.getHeight() ?? 0,
        ORDER_GRAB,
      );
    };
    // 주문 선 가까이에서 누른 손(정민님 10-19 "주문 창 열면 차트가 멈춤"): 예전에는 누르는 순간 선을 잡고 차트의 끌기 · 확대를 껐다 —
    // 선이 지금가 근처(지정가 · 손절 · 익절)에 몰려 있어 차트를 끌려던 손이 선을 잡았고, 손을 뗀 기록을 놓치면 끄기가 남았다. 이제는
    // 누른 뒤 처음 4px 움직임이 세로일 때만 선을 잡고(가로 = 차트 끌기 그대로), 잡은 동안만 끈다. 포인터를 잃어도 되돌린다.
    let pressed: { key: string; x: number; y: number; id: number } | null = null;
    const release = (id: number | null) => {
      pressed = null;
      if (!dragKey) return;
      dragKey = null;
      if (id !== null && box.hasPointerCapture(id)) box.releasePointerCapture(id);
      chart?.applyOptions(handling(interactive));
    };
    const down = (e: PointerEvent) => {
      if (dragKey) return;
      const key = nearLine(local(e));
      pressed = key && chart ? { key, x: e.clientX, y: e.clientY, id: e.pointerId } : null;
    };
    const move = (e: PointerEvent) => {
      const at = local(e);
      if (pressed && !dragKey && chart) {
        const dx = Math.abs(e.clientX - pressed.x);
        const dy = Math.abs(e.clientY - pressed.y);
        if (dx + dy >= 4) {
          if (dy > dx) {
            dragKey = pressed.key;
            box.setPointerCapture(pressed.id);
            chart.applyOptions(handling(false));
          }
          pressed = null;
        }
      }
      if (dragKey) {
        e.preventDefault();
        e.stopPropagation();
        const p = candles?.coordinateToPrice(at.y);
        if (p !== null && p !== undefined && Number.isFinite(p)) onorderline?.(dragKey, p);
        return;
      }
      const cursor = nearLine(at) ? 'ns-resize' : '';
      if (box.style.cursor !== cursor) box.style.cursor = cursor;
    };
    const up = (e: PointerEvent) => {
      release(e.pointerId);
      afterGesture();
    };
    const lost = () => release(null);
    box.addEventListener('pointerdown', down, true);
    box.addEventListener('pointermove', move, true);
    box.addEventListener('pointerup', up, true);
    box.addEventListener('pointercancel', up, true);
    box.addEventListener('lostpointercapture', lost, true);
    box.addEventListener('dblclick', afterGesture, true);
    applyData();
    applyOrderLines();
    return () => {
      box.removeEventListener('dblclick', reset);
      box.removeEventListener('pointerdown', down, true);
      box.removeEventListener('pointermove', move, true);
      box.removeEventListener('pointerup', up, true);
      box.removeEventListener('pointercancel', up, true);
      box.removeEventListener('lostpointercapture', lost, true);
      box.removeEventListener('dblclick', afterGesture, true);
      chart?.timeScale().unsubscribeSizeChange(onPlotSize);
      cancelAnimationFrame(scaleFrame);
      orderPriceLines = [];
      cancelAnimationFrame(easeRaf);
      cancelAnimationFrame(measureFrame);
      onplotright?.(plotOwner, null);
      rangeEase = null;
      ro.disconnect();
      chart?.remove();
      chart = null;
      candles = null;
      volume = null;
      markers = null;
      maSeries = new Map();
      emaSeries = new Map();
      bbSeries = [];
      vwapSeries = [];
      priceLines = [];
      rsiSeries = null;
      macdSeries = [];
      cvdSeries = null;
    };
  });

  /** 주문 선 — 지정가 = 글자색 실선, 손절 = 경고색 점선, 익절 = 흐린 점선(축 표지에 이름 · 값). */
  function applyOrderLines(): void {
    if (!candles || !palette) return;
    for (const l of orderPriceLines) candles.removePriceLine(l);
    const c = palette;
    orderPriceLines = orderLines.map((l) =>
      candles!.createPriceLine({
        price: l.price,
        color: orderColor(c, l.tone),
        lineWidth: 2,
        lineStyle:
          l.tone === 'limit' || l.tone === 'raise' || l.tone === 'tp-move'
            ? LineStyle.Solid
            : l.tone === 'held' || l.tone === 'tp-held'
              ? LineStyle.Dotted
              : l.tone === 'inval'
                ? LineStyle.SparseDotted
                : LineStyle.Dashed,
        // v2 = 축 상자 대신 오른쪽 끝 글자(refreshPills) — 상자 가격표 없음(정민님 10-25).
        axisLabelVisible: !textAxis,
        title: textAxis ? '' : l.title,
      }),
    );
    refreshPills();
  }

  $effect(() => {
    void orderLines;
    applyOrderLines();
  });

  $effect(() => {
    // 봉·세션·시각이 바뀌면 — 같은 보기(resetKey)면 바뀐 봉만, 아니면 전체.
    void [bars, sessions, times, formingLast, resetKey];
    applyData();
  });

  $effect(() => {
    void [overlays, levels, planZones, marks, cuts, breakMarks, budget, callouts, rsiOn, macdOn, cvdOn, volumeOn, show.ma, show.ema, show.bollinger, show.profile, show.swings, show.zones, show.range, show.structure, show.orderBlocks, show.fvg, show.patterns, show.setups, setupFocus, show.rsi, show.macd, show.cvd, show.vwap, show.vwapBands, show.avwap];
    applyOverlays();
    applyMarkers();
  });

  $effect(() => {
    chart?.applyOptions({ localization: { locale: 'ko-KR', timeFormatter: (t: Time) => timeText(t) } });
    const f = fmt;
    candles?.applyOptions({ priceFormat: { type: 'custom', minMove: 10 ** -digits, formatter: (p: number) => f.format(p) } });
  });

  // ── 기간 단추 ──
  // 봉이 기간보다 짧아 "전체"와 같아지는 단추는 뺀다(60봉 미니 차트에 같은 단추 넷을 두지 않게). "전체"만 남으면 줄을 숨긴다.
  const periodSpans = $derived(new Map(periodsFor(bars).map((p) => [p, periodSpan(bars, p)] as const)));
  const periods = $derived.by<Period[]>(() => {
    const out = [...periodSpans].filter(([p, n], i, all) => p === 'ALL' || (n < bars.length && all.findIndex(([, m]) => m === n) === i)).map(([p]) => p);
    return out.length > 1 ? out : [];
  });
  const activePeriod = $derived.by<Period | null>(() => {
    if (!range) return null;
    const n = bars.length;
    if (Math.round(range.to) < n - 1) return null;
    const w = Math.round(Math.min(range.to, n - 0.5) - Math.max(range.from, -0.5));
    for (const p of periods) {
      const span = clampWindow(n, n, periodSpans.get(p) ?? 0);
      if (Math.abs(span.to - span.from - w) <= 1) return p;
    }
    return null;
  });

  function choosePeriod(p: Period) {
    showLast(periodSpans.get(p) ?? bars.length);
  }

  const lastIndex = $derived(bars.length ? bars.length - 1 : null);
  const shownIndex = $derived(hover ?? lastIndex);
  /** 봉 → 그 봉의 큰 하루 변동 표지(툴팁·누름). */
  const breakAt = $derived.by(() => {
    const at = new Map<number, BreakMark[]>();
    for (const p of breakPlaces(breakMarks, bars, times && times.length === bars.length ? times : null)) {
      at.set(p.index, [...(at.get(p.index) ?? []), p.mark]);
    }
    return at;
  });
  const hoverBreaks = $derived(hover !== null ? (breakAt.get(hover) ?? []) : []);
  const shown = $derived(shownIndex !== null ? (bars[shownIndex] ?? null) : null);
  const change = $derived(shownIndex !== null && overlays && shownIndex < overlays.change_pct.length ? (overlays.change_pct[shownIndex] ?? null) : null);
  const shownSession = $derived(shownIndex !== null && sessions ? (sessions[shownIndex] ?? null) : null);
  const vol = new Intl.NumberFormat('en-US');

  function pctText(v: number | null): string {
    if (v === null) return '—';
    return `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(2)}%`;
  }

  const tipLeft = $derived(pointerX > plotW / 2);
  const formingShown = $derived(formingLast && shownIndex === bars.length - 1);
  const volumeText = $derived(shown && shown.volume !== null ? vol.format(shown.volume) : '—');
  /** 보이는 봉의 거래량 기준(서버 글자) — 서버가 그 봉에 밝히지 않았으면 null. */
  const shownBasis = $derived.by(() => {
    const code = shownIndex !== null && volumeBases ? (volumeBases[shownIndex] ?? null) : null;
    return code === null ? null : (basisNames?.find((b) => b.code === code)?.text ?? null);
  });
</script>

<div class="chart" class:interactive bind:this={host} data-bars={bars.length}>
  {#if interactive && !legend}
    {@render periodRow()}
    {@render readoutLine()}
  {/if}
  <div class="plot" role="img" aria-label={label}>
    <div class="box" class:interactive bind:this={box} style:height="{height + lowerPanes}px"></div>
    {#if pins && interactive}<div class="pins">{@render pins(pinApi)}</div>{/if}
    {#if interactive && axisSlot}
      <!-- 가격 칸 가격축 손잡이(투명) — 위아래로 끌기 = 세로 늘이기 · 줄이기, 두 번 누르기 = 자동 범위. 손가락 끌기가 페이지를 움직이지 않게 touch-action: none. -->
      <div class="paxis" bind:this={axisEl} style:left="{axisSlot.left}px" style:width="{axisSlot.width}px" style:height="{axisSlot.height}px" aria-hidden="true" use:tip={'위아래로 끌면 세로 범위를 늘이고 줄인다 · 두 번 누르면 자동 범위'}></div>
    {/if}
    {#if manualScale && scaleSlot && scaleSlot.axis > 0}
      <!-- 가격축을 끌어 세로 범위를 맞춘 동안만 — 누르면 자동 범위로(가격축 두 번 누르기와 같다). -->
      <button type="button" class="auto" style:top="{scaleSlot.bottom - 24}px" style:width="{scaleSlot.axis - 4}px" aria-label="가격축 자동 범위로" use:tip={'가격축 자동 범위로(가격축 두 번 누르기와 같다)'} onclick={setAutoScale}>자동</button>
    {/if}
    {#if interactive && legend}
      <div class="lgd tnum">
        <div class="lgh">
          {@render readoutLine()}
          <button type="button" class="fold" aria-label={legendOpen ? '범례 접기' : '범례 펼치기'} aria-expanded={legendOpen} onclick={() => (legendOpen = !legendOpen)}>
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" class:down={!legendOpen} aria-hidden="true"><path d="M6 15l6-6 6 6" /></svg>
          </button>
        </div>
        {#if legendOpen}{@render legend(shownIndex)}{/if}
      </div>
      {#if volumePane && volumeOn && shown && paneTop.volume !== null}
        <p class="vlg tnum" class:v2 style:top="{paneTop.volume + 3}px">{#if v2}{@render foldBtn('volume', '거래량')}{/if}거래량 <b>{volumeText}</b>{#if shownBasis}<span class="basis">{shownBasis}</span>{/if}{#if v2 && volumeNote}<span class="basis">{volumeNote}</span>{/if}</p>
      {/if}
      {#if rsiOn && overlays?.rsi && paneTop.rsi !== null}
        {@const v = shownIndex !== null ? (overlays.rsi.values[shownIndex] ?? null) : null}
        <p class="vlg tnum" class:v2 style:top="{paneTop.rsi + 3}px">{#if v2}{@render foldBtn('rsi', 'RSI')}{/if}RSI <span>{overlays.rsi.period}{v2 ? ' · 종가 · 70/30' : ''}</span> <b>{v === null ? '—' : v.toFixed(1)}</b></p>
      {/if}
      {#if macdOn && overlays?.macd && paneTop.macd !== null}
        {@const m = overlays.macd}
        {@const i = shownIndex}
        <p class="vlg tnum" class:v2 style:top="{paneTop.macd + 3}px">
          {#if v2}{@render foldBtn('macd', 'MACD')}{/if}MACD <span>{m.fast} {m.slow} {m.signal}</span>
          <b>{i !== null && m.macd[i] !== null && m.macd[i] !== undefined ? fmt.format(m.macd[i] as number) : '—'}</b>
          <b class="sig">{i !== null && m.signal_line[i] !== null && m.signal_line[i] !== undefined ? fmt.format(m.signal_line[i] as number) : '—'}</b>
          <b class:up={(i !== null ? (m.histogram[i] ?? 0) : 0) > 0} class:down={(i !== null ? (m.histogram[i] ?? 0) : 0) < 0}>{i !== null && m.histogram[i] !== null && m.histogram[i] !== undefined ? fmt.format(m.histogram[i] as number) : '—'}</b>
        </p>
      {/if}
      {#if cvdOn && overlays?.cvd && paneTop.cvd !== null}
        {@const cv = overlays.cvd}
        {@const b = shownIndex !== null ? (cv.bars[shownIndex] ?? null) : null}
        <p class="vlg tnum" class:v2 style:top="{paneTop.cvd + 3}px">
          {#if v2}{@render foldBtn('cvd', 'CVD')}{/if}CVD <span>{CVD_PERIOD_LABEL[cv.period] ?? cv.period}마다 0부터 · 속 빈 봉 = 근사</span>
          {#if b?.candle}
            <b class:up={b.candle[3] > b.candle[0]} class:down={b.candle[3] < b.candle[0]}>{cvdFmt.format(b.candle[3])}</b>
            <span>{b.basis ? (CVD_BASIS_LABEL[b.basis] ?? b.basis) : ''}{b.delta !== null ? ` · 이 봉 ${cvdFmt.format(b.delta)}` : ''}</span>
            {#if b.quality && b.quality !== 'HEALTHY'}<span class="basis">원천 {qualityText(b.quality)}</span>{/if}
            {#if b.why}<span class="basis">{b.why}</span>{/if}
          {:else}
            <span class="basis">{b?.why ?? cv.blank_reason ?? '이 봉의 CVD 값이 이 쪽에 오지 않음'}</span>
          {/if}
        </p>
      {/if}
    {/if}
    {#if interactive && hover !== null && shown && !(!legend || hoverZone || hoverStruct || hoverBreaks.length)}
      <!-- 가리킨 봉의 날짜·시각 — 아래 시간축 대신 차트 위에(정민님 10-25: 맨 아래라 어느 봉인지 안 보였다). -->
      <div class="tchip tnum" style:--x="{pointerX}px" aria-hidden="true">{barLabel(shown)}</div>
    {/if}
    {#if interactive && hover !== null && shown && (!legend || hoverZone || hoverStruct || hoverBreaks.length)}
      <div class="float tnum" class:left={tipLeft} style:--x="{pointerX}px" aria-hidden="true">
        <b>{barLabel(shown)}{shownSession && shownSession !== 'REGULAR' ? ` · ${SESSION_LABEL[shownSession as Session] ?? shownSession}` : ''}</b>
        {#if !legend}
          <span>시가 {priceText(shown.open)}</span>
          <span>고가 {priceText(shown.high)}</span>
          <span>저가 {priceText(shown.low)}</span>
          <span>종가 {priceText(shown.close)}{#if overlays} <i class:up={(change ?? 0) > 0} class:down={(change ?? 0) < 0}>{pctText(change)}</i>{/if}</span>
          <span>거래량 {volumeText}</span>
          {#if shownBasis}<span class="basis">{shownBasis}</span>{/if}
        {/if}
        {#if hoverZone}
          <span class="zone">
            {#each [...zoneLines(hoverZone), ...edgeZoneLines(overlays?.edge_stats, hoverZone.zone.id), ...(structureOn ? zoneEvidenceLines(overlays?.structure, hoverZone.zone.id) : [])] as text, k (k)}<span class:zh={k === 0}>{text}</span>{/each}
          </span>
        {/if}
        {#if hoverStruct}
          <span class="zone">
            {#each structureLines(hoverStruct) as text, k (k)}<span class:zh={k === 0}>{text}</span>{/each}
          </span>
        {/if}
        {#each hoverBreaks as mark (mark.status + mark.trade_date)}
          <span class="zone">
            {#each breakLines(mark) as text, k (k)}<span class:zh={k === 0}>{text}</span>{/each}
            {#if mark.verdict?.evidence_url}<span>누르면 근거 열기</span>{/if}
          </span>
        {/each}
      </div>
    {/if}
  </div>
  {#if v2 && (folded.volume || (folded.rsi && rsiAvail) || (folded.macd && macdAvail) || (folded.cvd && cvdAvail))}
    <div class="folds" role="group" aria-label="접은 칸">
      {#if volumePane && folded.volume}<span class="fh">{@render foldBtn('volume', '거래량')}거래량</span>{/if}
      {#if folded.rsi && rsiAvail}<span class="fh">{@render foldBtn('rsi', 'RSI')}RSI {overlays?.rsi?.period ?? ''}</span>{/if}
      {#if folded.macd && macdAvail}<span class="fh">{@render foldBtn('macd', 'MACD')}MACD</span>{/if}
      {#if folded.cvd && cvdAvail}<span class="fh">{@render foldBtn('cvd', 'CVD')}CVD</span>{/if}
    </div>
  {/if}
  {#if interactive && legend}{@render periodRow()}{/if}
</div>

{#snippet foldBtn(k: 'volume' | 'rsi' | 'macd' | 'cvd', name: string)}
  <button type="button" class="pfold" aria-expanded={!folded[k]} aria-label="{name} 칸 {folded[k] ? '펴기' : '접기'}" onclick={() => fold(k)}>
    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d={folded[k] ? 'M9 6l6 6-6 6' : 'M6 9l6 6 6-6'} /></svg>
  </button>
{/snippet}

{#snippet periodRow()}
  {#if periods.length}
    <!-- 보이는 기간 = 데스크 공용 세그먼트(미끄러지는 면 — 탭 · 세그먼트 선택 표시는 하나). 고른 기간이 없으면(직접 끌어 맞춤) 표시 없음. -->
    <div class="periods">
      <Segmented label="보이는 기간" options={periods.map((p) => ({ id: p, label: PERIOD_LABEL[p] }))} value={(activePeriod ?? '') as Period} onchange={(p) => choosePeriod(p as Period)} />
    </div>
  {/if}
{/snippet}

{#snippet readoutLine()}
  <p class="readout tnum" aria-live="off">
    {#if shown}
      <span class="d">{barLabel(shown)}{hover === null ? ' · 마지막 봉' : ''}{formingShown ? ' · 형성 중' : ''}</span>
      {#if shownSession && shownSession !== 'REGULAR'}<span class="s">{SESSION_LABEL[shownSession as Session] ?? shownSession}</span>{/if}
      <span><i>시</i> {priceText(shown.open)}</span><span><i>고</i> {priceText(shown.high)}</span><span><i>저</i> {priceText(shown.low)}</span><span><i>종</i> {priceText(shown.close)}</span>
      {#if overlays}<span class:up={(change ?? 0) > 0} class:down={(change ?? 0) < 0}>{pctText(change)}</span>{/if}
      {#if !volumePane}<span><i>거래량</i> {volumeText}</span>{/if}
      {#if shown.quality !== 'HEALTHY'}<span class="q">품질 이상</span>{/if}
    {/if}
  </p>
{/snippet}

<style>
  /* 차트·판독줄·기간 단추는 글자 선택·길게 누르기 메뉴 대상이 아니다(2026-09-28 폰 피드백). */
  .chart {
    display: grid;
    gap: 4px;
    min-width: 0;
    -webkit-user-select: none;
    user-select: none;
    -webkit-touch-callout: none;
    -webkit-tap-highlight-color: transparent;
  }

  .plot {
    position: relative;
  }

  /* 사실 아이콘 층 — 가격 칸 위에 겹친다. 층 자체는 손을 통과시키고 아이콘(단추)만 받는다. */
  .pins {
    position: absolute;
    left: 0;
    top: 0;
    width: 0;
    height: 0;
    z-index: 3;
    pointer-events: none;
  }

  /* 미니 차트 = 페이지 스크롤·확대는 그대로. 작업 차트 = 세로 스크롤만 브라우저에, 가로·핀치는 차트가. */
  .box {
    width: 100%;
    touch-action: manipulation;
  }

  .box.interactive {
    cursor: crosshair;
    touch-action: pan-y;
  }

  /* 가격 칸 가격축 손잡이 — 투명, 위아래 끌기 커서. 손가락 끌기가 페이지 스크롤 · 확대로 새지 않게 touch-action: none.
     "자동" 단추(z 3)와 사실 아이콘(z 3)보다 아래. */
  .paxis {
    position: absolute;
    top: 0;
    z-index: 2;
    cursor: ns-resize;
    touch-action: none;
    -webkit-user-select: none;
    user-select: none;
  }

  /* 세로 범위를 손으로 맞춘 동안 가격축 아래 끝의 "자동"(TradingView 의 자동 단추 자리) — 기간 단추와 같은 켜짐 모양. */
  .auto {
    position: absolute;
    right: 2px;
    z-index: 3;
    height: 20px;
    padding: 0;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    background: var(--s2);
    font-size: var(--fs-12);
    color: var(--ink);
  }

  .auto:hover {
    background: var(--s3);
  }

  .periods {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  /* 차트 안 범례(왼쪽 위) — 바탕을 살짝 깔아 봉 위에서도 읽힌다. 차트 조작(끌기·확대)은 범례 밖에서. */
  .lgd {
    position: absolute;
    left: 6px;
    top: 4px;
    z-index: 2;
    display: grid;
    gap: 1px;
    max-width: calc(100% - 90px);
    padding: 2px 4px 4px;
    border-radius: var(--r-chip);
    background: color-mix(in srgb, var(--bg) 82%, transparent);
  }

  .lgh {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .lgd .readout {
    font-size: var(--fs-13);
  }

  .readout i {
    font-style: normal;
    color: var(--ink3);
  }

  .fold {
    flex: none;
    width: 24px;
    height: 24px;
    display: grid;
    place-items: center;
    border-radius: var(--r-chip);
    color: var(--ink3);
  }

  .fold:hover {
    background: var(--s2);
    color: var(--ink);
  }

  .fold svg.down {
    transform: rotate(180deg);
  }

  /* 아래 칸 이름표 — 각 칸의 왼쪽 위(칸 위 끝은 그린 뒤 잰 값). 로고는 끄고 출처 툴팁에 표기. */
  .vlg {
    position: absolute;
    left: 6px;
    z-index: 2;
    display: flex;
    gap: 8px;
    margin: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
    pointer-events: none;
  }

  /* v2 칸 머리 — 접기 단추만 누를 수 있다(칸 위 끌기 · 확대는 차트로). */
  .vlg.v2 {
    align-items: center;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .pfold {
    width: 22px;
    height: 22px;
    display: grid;
    place-items: center;
    border-radius: 4px;
    color: var(--ink3);
    pointer-events: auto;
  }

  .pfold:hover {
    background: var(--s2);
    color: var(--ink);
  }

  .folds {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 16px;
    border-top: 1px solid var(--line2);
    padding: 2px 0;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .fh {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .vlg b {
    font-weight: 500;
    color: var(--ink2);
  }

  .vlg b.sig {
    color: var(--ink);
    font-weight: 600;
  }

  .readout {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 12px;
    min-height: 20px;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .d {
    color: var(--ink);
  }

  .s {
    color: var(--ink);
    font-weight: 600;
  }

  .q {
    color: var(--ink);
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  .float {
    position: absolute;
    top: 8px;
    left: calc(var(--x) + 14px);
    display: grid;
    gap: 1px;
    padding: 6px 8px;
    background: var(--glass-strong);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-12);
    color: var(--ink2);
    pointer-events: none;
    white-space: nowrap;
    z-index: 2;
  }

  .tchip {
    position: absolute;
    top: 4px;
    left: clamp(64px, var(--x), calc(100% - 64px));
    transform: translateX(-50%);
    padding: 2px 8px;
    background: var(--ink2);
    color: var(--bg);
    border-radius: var(--r-chip);
    font-size: var(--fs-12);
    pointer-events: none;
    white-space: nowrap;
    z-index: 2;
  }

  .float.left {
    left: auto;
    right: calc(100% - var(--x) + 14px);
  }

  .float b {
    color: var(--ink);
    font-weight: 500;
  }

  .float i {
    margin-left: 6px;
    font-style: normal;
  }

  /* 거래량 기준(서버 글자) — 거래량 줄 바로 아래, 한 단계 흐리게. */
  .float .basis {
    color: var(--ink3);
  }

  /* 존 근거 — 줄을 자르지 않고 접는다(폰 360px 에서도 칸 안에). */
  .float .zone {
    display: grid;
    gap: 1px;
    margin-top: 4px;
    padding-top: 4px;
    border-top: 1px solid var(--line2);
    max-width: min(280px, 62vw);
    white-space: normal;
    overflow-wrap: anywhere;
  }

  .float .zh {
    color: var(--ink);
  }
</style>
