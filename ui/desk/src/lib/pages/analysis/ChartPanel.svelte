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
  import { untrack } from 'svelte';
  import { contractGaps } from '../../shell/gaps.svelte';
  import { NO_REASON, reasonText } from '../../blank';
  import { CHART_TFS, isIntradayTf, type ChartData, type ChartEnvelope, type ChartTf } from '../../data/instrument';
  import { desk, requestInstrument } from '../../data/client.svelte';
  import { appendOlder, sliceOlder } from './chartPages';
  import { SESSION_LABEL, type Session } from '../../data/live';
  import type { FetchError } from '../../data/protocol';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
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
  import CandleChart, { type Level, type Mark, type OverlayShow, type PlanBox } from './CandleChart.svelte';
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
    setupsInRail = false,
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
    /** 셋업 머리 줄(판정한 날 · 뺀 봉)을 옆 패널이 말한다 — 범례에서 다시 말하지 않는다(한 사실 한 곳). */
    setupsInRail?: boolean;
  } = $props();

  const TF_LABEL: Record<string, string> = { D1: '일봉', M5: '5분', M1: '1분', W1: '주봉', MN1: '월봉' };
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
  const quote = $derived(live?.quote ?? null);
  const watchState = $derived(live?.watch ?? null);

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

  function signed(text: string | null): string {
    if (text === null) return '';
    return text.startsWith('-') ? `−${text.slice(1)}` : `+${text}`;
  }
  const VENUE_LABEL: Record<string, string> = { J: 'KRX', UN: '통합(KRX+NXT)', NX: 'NXT', NAS: '나스닥', NYS: 'NYSE', AMS: 'AMEX', BAQ: '주간거래', BAY: '주간거래', BAA: '주간거래' };
  const TIER_LABEL: Record<string, string> = { WS: '실시간 소켓', REST: 'REST 2초', NONE: '대기' };
  const qtyFmt = new Intl.NumberFormat('ko-KR');
  // 시안의 실시간 줄 '체결강도' — live.quote 계약에 없음(지어내지 않고 계약 공백 목록에).
  $effect(() => {
    if (!live?.quote?.price) return;
    untrack(() => contractGaps.register('실시간 줄 체결강도', 'live.quote(ui 실시간 계약)에 체결강도 필드 없음'));
  });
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
  const lean = $derived(budget && !chartPrefs.reading);
  /** 예산 보기가 켜는 겹침(값이 있을 때만): 이동평균(20·60일 — 거르기는 차트) · 존(가장 가까운 둘) · 고른 셋업 도형(정민님 10-19). */
  const LEAN_KEYS: ReadonlySet<OverlayKey> = new Set(['ma', 'zones', 'setups']);
  /** 켜져 있고 값이 있는 겹침(범례에 줄이 생긴다). */
  const enabled = $derived<OverlayShow>(Object.fromEntries(INDICATORS.map((d) => [d.key, (lean ? LEAN_KEYS.has(d.key) : overlayPrefs[d.key]) && !unavailable(d.key)])) as OverlayShow);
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
  const indicatorItems = $derived<IndicatorItem[]>(INDICATORS.map((d) => ({ ...d, on: lean ? LEAN_KEYS.has(d.key) : overlayPrefs[d.key], off: unavailable(d.key), observe: roleOf(d.key) })));
  /**
   * 지표 창에서 하나를 켜고 끔. 예산 보기(첫 화면, [차트 읽기] 꺼짐)는 고른 겹침을 그리지 않으므로(정민님 10-19 "지표 안뜨는거 대다수"),
   * 예산 보기에서 고르면 [차트 읽기]를 켜고 그 겹침을 창이 보이던 반대 상태로 둔다 — 누른 것이 바로 차트에 보인다.
   */
  function toggleIndicator(key: OverlayKey) {
    if (!lean) {
      toggleOverlay(key);
      return;
    }
    const want = !LEAN_KEYS.has(key);
    setReading(true);
    if (overlayPrefs[key] !== want) toggleOverlay(key);
  }
  const enabledCount = $derived(INDICATORS.filter((d) => enabled[d.key]).length);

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

{#snippet liveLine()}
  {#if live}
    <p class="live tnum" aria-live="off">
      <span class="rt"><i aria-hidden="true"></i>실시간</span>
      {#if quote?.price}
        <span class="px">{priceText(quote.price)}</span>
        {#if quote.change !== null}<span class:up={(quote.change_pct ?? 0) > 0} class:down={(quote.change_pct ?? 0) < 0}>{signed(quote.change)}{quote.change_pct !== null ? ` (${quote.change_pct > 0 ? '+' : quote.change_pct < 0 ? '−' : ''}${Math.abs(quote.change_pct).toFixed(2)}%)` : ''}</span>{/if}
        {#if quote.ask}<span><span class="dim">매도1</span> {priceText(quote.ask)}{#if quote.ask_size !== null} × {qtyFmt.format(quote.ask_size)}{/if}</span>{/if}
        {#if quote.bid}<span><span class="dim">매수1</span> {priceText(quote.bid)}{#if quote.bid_size !== null} × {qtyFmt.format(quote.bid_size)}{/if}</span>{/if}
      {/if}
      {#if watchState}
        <span class="dim">{watchState.session ? SESSION_LABEL[watchState.session as Session] : '장 닫힘'} · {VENUE_LABEL[watchState.venue ?? ''] ?? watchState.venue ?? '—'} · {TIER_LABEL[watchState.tier]}</span>
        {#if quote?.price_received_at}<span class="dim">수신 {kstStamp(quote.price_received_at, now.minute)}</span>{/if}
      {#if quote?.quoted_at}<span class="dim">거래소 호가 시각 {kstStamp(quote.quoted_at, now.minute)}</span>{/if}
        {#if watchState.state === 'FAILING'}<span class="warn" use:tip={watchState.detail}>수집 실패 — {watchState.detail ?? NO_REASON}</span>{/if}
        {#if watchState.state === 'STARTING'}<span class="dim">수집기가 받아 오는 중</span>{/if}
      {:else}
        <span class="dim">{live.watch_blank_reason ?? '실시간 대기'}</span>
      {/if}
    </p>
  {:else if desk.liveError && data && desk.liveKey === `${data.market}/${data.symbol}`}
    <p class="live dim">실시간 보기 불가 — {desk.liveError.message}</p>
  {/if}
{/snippet}

<div class="panel" style:min-height={!data || data.bars?.length ? `${height + 64}px` : null}>
  {#if data}
    <div class="bar" role="toolbar" aria-label="차트 도구">
      <div class="seg tfs" role="group" aria-label="봉 단위">
        {#each shownTfs as t (t.tf)}
          <button type="button" class="tb" class:on={t.tf === tf} aria-pressed={t.tf === tf} disabled={!t.available} use:tip={!t.available ? t.blank_reason : null} onclick={() => pickTf(t.tf as ChartTf)}>{TF_LABEL[t.tf] ?? t.tf}</button>
        {/each}
      </div>
      {#if !tvMode}
        <span class="sep" aria-hidden="true"></span>
        <button type="button" class="tb" disabled={!data.bars?.length} onclick={() => (indicatorsOpen = true)}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" aria-hidden="true"><path d="M4 18l5-6 4 3 7-9" /></svg>
          지표
          {#if enabledCount}<span class="cnt">{enabledCount}</span>{/if}
        </button>
      {/if}
      {#if intraday && !tvMode}
        <button type="button" class="tb" class:on={chartPrefs.ext} aria-pressed={chartPrefs.ext} use:tip={'프리·애프터·주간거래 분봉(지난 거래일 = 분봉 백필, 오늘 = 수집기 REST 테이프·이 종목을 보는 동안 받은 것 — 러너 판단에는 들어가지 않는다)'} onclick={toggleExt}>장외 포함</button>
      {/if}
      {#if onanchor && !tvMode && show.avwap}
        <button type="button" class="tb" class:on={picking} aria-pressed={picking} use:tip={'켠 뒤 차트의 봉을 누르면 그 봉부터의 앵커드 VWAP 을 서버가 그린다(일봉 · 분봉)'} onclick={() => ((picking = !picking), (pickNote = null))}>앵커 VWAP</button>
        {#if anchor !== null}
          <button type="button" class="tb" use:tip={'고른 앵커를 지운다'} onclick={() => onanchor?.(null)}>앵커 지우기</button>
        {/if}
      {/if}
      {#if budget && !tvMode}
        <button type="button" class="tb" class:on={chartPrefs.reading} aria-pressed={chartPrefs.reading} use:tip={'켜면 지표 창에서 고른 겹침 · 계획 자리 · 참고 레벨(거래 집중 · 가치 영역 · 매물대 · 전일 고저)을 더해 그린다. 끄면 봉 · 거래량 · 20·60일선 · 가장 가까운 지지·저항 · 봇 레벨만.'} onclick={() => setReading(!chartPrefs.reading)}>차트 읽기</button>
      {/if}
      <span class="grow"></span>
      {#if pending}<LoadingNote label={TF_LABEL[tf] ?? null} {since} />{/if}
      {#if olderBusy}<span class="older">지난 {pageUnit(data.tf)} 받는 중</span>{/if}
      {#if pickNote}<span class="older">{pickNote}</span>{:else if picking}<span class="older">앵커로 쓸 봉을 누르세요</span>{/if}
      {#if data.market === 'US'}
        <div class="seg" role="group" aria-label="차트 원천">
          <button type="button" class="tb" class:on={!tvMode} aria-pressed={!tvMode} onclick={() => setView('ours')}>우리 차트</button>
          <button type="button" class="tb" class:on={tvMode} aria-pressed={tvMode} use:tip={'TradingView 무료 위젯(보조 · 자체 데이터)'} onclick={() => setView('tv')}>TradingView</button>
        </div>
      {/if}
      {#if bigHref}
        <a class="tb big" href={bigHref}>차트 크게 <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M7 17L17 7M9 7h8v8" /></svg></a>
      {/if}
    </div>
    {#if tvMode}
      <TradingViewChart symbol={data.symbol} listing={live?.listing ?? null} interval={TV_INTERVAL[data.tf] ?? 'D'} {height} />
      {@render liveLine()}
    {:else if view && view.bars.length}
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
        {marks}
        {height}
        overlays={ov}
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
      {@render liveLine()}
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

  .seg {
    display: flex;
    gap: 2px;
  }

  /* 봉 단위 = 펼친 단추 줄(정민님 10-19 시안 — 고른 단위 = 면 + 굵게). */
  .tfs .tb.on {
    background: var(--s3);
    font-weight: 600;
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

  /* 실시간 줄(차트 바로 아래, 정민님 10-19 시안) — 가격 · 매도1/매수1 · 세션 · 수신. */
  .live {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 16px;
    padding: 6px 0;
    border-top: 1px solid var(--line);
    font-family: var(--f-mono);
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .live .rt {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-family: var(--f-sans);
    color: var(--live);
  }

  .live .rt i {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: currentColor;
  }

  .live > .dim,
  .live .warn {
    font-family: var(--f-sans);
  }

  .live .px {
    font-size: var(--fs-16, 16px);
    color: var(--ink);
  }

  .live .up {
    color: var(--up);
  }

  .live .down {
    color: var(--down);
  }

  .live .dim {
    color: var(--ink3);
  }

  .live .warn {
    color: var(--ink);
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

  .older {
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
