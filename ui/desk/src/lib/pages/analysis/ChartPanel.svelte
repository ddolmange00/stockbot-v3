<script lang="ts">
  /**
   * 차트 칸(종합 · 차트 탭) — `ui.instrument_chart.v1` 봉 + 서버 겹침 값(이동평균 · 볼린저 · 매물대 · 스윙 지지/저항 · 52주 고저)
   * + 러너 레벨 + 공시 핀. 시간틀 = 일봉 · 5분봉 · 1분봉(분봉은 lake 적재 뒤에만 봉이 있고, 없으면 "분봉 적재 전" 한 줄).
   * 겹침 토글은 그릴 것만 고른다 — 값이 없는 겹침은 단추를 끄고 사유를 툴팁에. 원천 메타(읽은 달 · 스키마 · 수신 시각)는 "출처".
   * 실시간(§19): 보고 있는 종목의 수집기 캐시 값을 덧붙인다 — 1분봉은 받은 분봉, 일봉은 정규장 진행 중 봉(공급자 당일 값), 5분봉은
   * 서버를 다시 묻는다(묶기는 서버 일). 분봉은 장외 세션(프리·애프터·주간거래)을 넣을지 고르고, 그 구간은 배경을 칠한다.
   * 미장은 TradingView 위젯을 보조 차트로 볼 수 있다(자체 데이터 — 출처 줄에 명시).
   */
  import { CHART_TFS, isIntradayTf, type ChartEnvelope, type ChartTf } from '../../data/instrument';
  import { desk } from '../../data/client.svelte';
  import { SESSION_LABEL, type Session } from '../../data/live';
  import type { FetchError } from '../../data/protocol';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { chartPrefs, setView, toggleExt } from './chartPrefs.svelte';
  import { withLive } from './liveChart';
  import TradingViewChart from './TradingViewChart.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import LoadingNote from '../../widgets/state/LoadingNote.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import CandleChart, { EMA_COLORS, MA_COLORS, type Level, type Mark, type OverlayShow, type PlanBox } from './CandleChart.svelte';
  import { overlayPrefs, toggleOverlay } from './overlayPrefs.svelte';
  import { patternLegend } from './patterns';
  import SourceNote from './SourceNote.svelte';
  import type { StructureZone } from '../../data/instrument';
  import { kstShort, priceText } from './view';

  let {
    env,
    error,
    pending,
    since = null,
    levels = [],
    planZones = [],
    runnerZone = null,
    marks = [],
    height = 380,
    tf = 'D1',
    ontf,
    onretry,
    onlevel,
    onmark,
  }: {
    env: ChartEnvelope | null;
    error: FetchError | null;
    pending: boolean;
    /** 지금 요청을 보낸 시각(받는 중일 때) — 진행 줄의 경과 시간. */
    since?: number | null;
    levels?: readonly Level[];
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
  } = $props();

  const TF_LABEL: Record<string, string> = { D1: '일봉', M5: '5분', M1: '1분', W1: '주봉', MN1: '월봉' };
  const data = $derived(env?.data ?? null);
  /** 이 차트 종목의 실시간 값(다른 종목의 것이면 null). */
  const live = $derived(data && desk.live && desk.live.market === data.market && desk.live.symbol === data.symbol ? desk.live : null);
  const view = $derived(data ? withLive(data, live, live ? desk.liveBars : [], chartPrefs.ext) : null);
  const resetKey = $derived(data ? `${data.market}/${data.symbol}/${data.tf}/${chartPrefs.ext ? 'ext' : 'reg'}` : null);
  const hasExtended = $derived(!!view?.sessions?.some((s) => s !== null && s !== 'REGULAR'));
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

  const TOGGLES: { key: keyof OverlayShow; label: string }[] = [
    { key: 'ma', label: '이동평균' },
    { key: 'ema', label: '지수 이동평균' },
    { key: 'bollinger', label: '볼린저' },
    { key: 'profile', label: '매물대' },
    { key: 'zones', label: '지지·저항 존' },
    { key: 'swings', label: '스윙 선' },
    { key: 'range', label: '252세션 고저' },
    { key: 'structure', label: '구조 표식' },
    { key: 'orderBlocks', label: '오더블록' },
    { key: 'fvg', label: 'FVG' },
    { key: 'patterns', label: '차트 패턴' },
  ];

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
      case 'bollinger':
        return ov.bollinger ? null : (ov.blank_reason ?? '볼린저 값 없음');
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

  const show = $derived<OverlayShow>({
    ma: overlayPrefs.ma && !unavailable('ma'),
    ema: overlayPrefs.ema && !unavailable('ema'),
    patterns: overlayPrefs.patterns && !unavailable('patterns'),
    bollinger: overlayPrefs.bollinger && !unavailable('bollinger'),
    profile: overlayPrefs.profile && !unavailable('profile'),
    swings: overlayPrefs.swings && !unavailable('swings'),
    zones: overlayPrefs.zones && !unavailable('zones'),
    range: overlayPrefs.range && !unavailable('range'),
    structure: overlayPrefs.structure && !unavailable('structure'),
    orderBlocks: overlayPrefs.orderBlocks && !unavailable('orderBlocks'),
    fvg: overlayPrefs.fvg && !unavailable('fvg'),
  });

  const sourceLines = $derived(
    data
      ? [
          data.tf === 'D1'
            ? `lake 완료 일봉 ${data.bar_count}봉`
            : data.rollup_rule
              ? `lake 완료 일봉을 묶은 ${TF_LABEL[data.tf] ?? data.tf} ${data.bar_count}개`
              : `lake·수집기 캐시 ${TF_LABEL[data.tf] ?? data.tf} ${data.bar_count}개`,
          data.rollup_rule,
          data.forming_last && data.rollup_rule ? `마지막 봉은 기간이 끝나지 않음(${data.bar_sessions?.at(-1) ?? '—'}세션까지)` : null,
          view && view.appended ? `실시간 덧붙임 ${view.appended}봉(수집기 캐시)` : null,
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
        ]
      : [],
  );
</script>

<div class="panel" style:min-height={!data || data.bars?.length ? `${height + 64}px` : null}>
  {#if data}
    <div class="bar">
      <div class="tfs" role="group" aria-label="시간틀">
        {#each shownTfs as t (t.tf)}
          <button
            type="button"
            class="tf"
            class:on={t.tf === tf}
            aria-pressed={t.tf === tf}
            use:tip={!t.available ? t.blank_reason : null}
            onclick={() => ontf?.(t.tf as ChartTf)}
          >
            {TF_LABEL[t.tf] ?? t.tf}
          </button>
        {/each}
      </div>
      {#if intraday && !tvMode}
        <button type="button" class="tf" class:on={chartPrefs.ext} aria-pressed={chartPrefs.ext} use:tip={'프리·애프터·주간거래 분봉(지난 거래일 = 분봉 백필, 오늘 = 수집기 REST 테이프·이 종목을 보는 동안 받은 것 — 러너 판단에는 들어가지 않는다)'} onclick={toggleExt}>장외 포함</button>
      {/if}
      {#if data.market === 'US'}
        <div class="tfs" role="group" aria-label="차트 원천">
          <button type="button" class="tf" class:on={!tvMode} aria-pressed={!tvMode} onclick={() => setView('ours')}>우리 차트</button>
          <button type="button" class="tf" class:on={tvMode} aria-pressed={tvMode} use:tip={'TradingView 무료 위젯(보조 · 자체 데이터)'} onclick={() => setView('tv')}>TradingView</button>
        </div>
      {/if}
      {#if pending}<LoadingNote label={TF_LABEL[tf] ?? null} {since} />{/if}
      {#if !tvMode}
        <div class="ovs" role="group" aria-label="겹쳐 그리기" hidden={!data.bars?.length}>
          {#each TOGGLES as o (o.key)}
            {@const off = unavailable(o.key)}
            <button type="button" class="ov" class:on={overlayPrefs[o.key] && !off} aria-pressed={overlayPrefs[o.key] && !off} disabled={!!off} use:tip={off} onclick={() => toggleOverlay(o.key)}>
              {o.label}
            </button>
          {/each}
        </div>
      {/if}
    </div>
    {#if live}
      <p class="live tnum" aria-live="off">
        {#if quote?.price}
          <span class="px">{priceText(quote.price)}</span>
          {#if quote.change !== null}<span class:up={(quote.change_pct ?? 0) > 0} class:down={(quote.change_pct ?? 0) < 0}>{signed(quote.change)}{quote.change_pct !== null ? ` (${quote.change_pct > 0 ? '+' : quote.change_pct < 0 ? '−' : ''}${Math.abs(quote.change_pct).toFixed(2)}%)` : ''}</span>{/if}
          {#if quote.bid && quote.ask}<span class="dim">매수 {priceText(quote.bid)} · 매도 {priceText(quote.ask)}</span>{/if}
        {/if}
        {#if watchState}
          <span class="dim">{watchState.session ? SESSION_LABEL[watchState.session as Session] : '장 닫힘'} · {VENUE_LABEL[watchState.venue ?? ''] ?? watchState.venue ?? '—'} · {TIER_LABEL[watchState.tier]}</span>
          {#if quote?.price_received_at}<span class="dim">수신 {kstStamp(quote.price_received_at, now.minute)}</span>{/if}
          {#if watchState.state === 'FAILING'}<span class="warn" use:tip={watchState.detail}>수집 실패 — {watchState.detail ?? '사유 미제공'}</span>{/if}
          {#if watchState.state === 'STARTING'}<span class="dim">수집기가 받아 오는 중</span>{/if}
        {:else}
          <span class="dim">{live.watch_blank_reason ?? '실시간 대기'}</span>
        {/if}
      </p>
    {:else if desk.liveError && desk.liveKey === `${data.market}/${data.symbol}`}
      <p class="live dim">실시간 보기 불가 — {desk.liveError.message}</p>
    {/if}
    {#if tvMode}
      <TradingViewChart symbol={data.symbol} listing={live?.listing ?? null} interval={TV_INTERVAL[data.tf] ?? 'D'} {height} />
    {:else if view && view.bars.length}
      <CandleChart
        bars={view.bars}
        sessions={view.sessions}
        times={view.times}
        timezone={data.timezone}
        formingLast={view.formingLast}
        volumeBases={view.bases}
        basisNames={data.volume_bases}
        {resetKey}
        {levels}
        {planZones}
        {marks}
        {height}
        overlays={ov}
        {show}
        label="{data.symbol} {TF_LABEL[data.tf] ?? data.tf} {view.bars.length}개"
        {onlevel}
        {onmark}
      />
      <p class="legend">
        {#if show.ma && ov}
          {#each ov.ma as m (m.window)}<span class="lg"><i style:background={MA_COLORS[m.window] ?? 'var(--ink2)'}></i>{m.window}{MA_UNIT[data.tf] ?? '봉'}</span>{/each}
        {/if}
        {#if show.ema && ov}
          {#each ov.ema as m (m.window)}<span class="lg"><i style:background={EMA_COLORS[m.window] ?? 'var(--ink2)'}></i>EMA {m.window}{MA_UNIT[data.tf] ?? '봉'}</span>{/each}
        {/if}
        {#if show.bollinger}<span class="lg"><i class="dash"></i>볼린저 20·2σ</span>{/if}
        {#if data.volume_bases?.length}<span class="lg">거래량: {data.volume_bases.map((b) => b.text).join(' · ')}</span>{/if}
        {#if show.profile && ov?.volume_profile}<span class="lg"><i class="box"></i>매물대 최근 {ov.volume_profile.bars_used}봉{ov.volume_profile.volume_bases?.length ? ` · ${ov.volume_profile.volume_bases.map((b) => b.text).join(' · ')}` : ''}</span>{/if}
        {#if runnerZone}<span class="lg">{#if runnerZone.status === 'READY' && runnerZone.has_zone}<i class="rbox"></i>러너 지지 존 {priceText(runnerZone.lo)}~{priceText(runnerZone.hi)} — 기준 {runnerZone.as_of_date ?? '—'} 종가 {priceText(runnerZone.anchor)} · 게시 {kstShort(runnerZone.published_at) ?? '—'}{:else if runnerZone.status === 'READY'}러너 지지 존 없음 — 기준가 {priceText(runnerZone.anchor)} 아래 지지 존 없음({runnerZone.as_of_date ?? '—'}){:else}러너 지지 존 — 없음: {runnerZone.blank_reason ?? '사유 미상'}{/if}</span>{/if}
        {#if show.zones && ov?.zones}<span class="lg"><i class="zsup"></i>지지 존 <i class="zres"></i>저항 존 · 진할수록 근거 많음 · 점선 = 이탈·역할 전환{ov.zones.runner ? ` — ${ov.zones.runner}` : ''}</span>{/if}
        {#if planZones.some((z) => z.tone !== 'runner') && ov?.zones?.runner}<span class="lg"><i class="box"></i>계획 자리 상자(같은 존 계산) — {ov.zones.runner}</span>{/if}
        {#if show.swings}<span class="lg"><i class="sup"></i>지지 <i class="res"></i>저항 · ▲▼ 확정 스윙</span>{/if}
        {#if show.structure}<span class="lg">▲▼ BOS·CHoCH(큰 글자 = 스윙, 작은 글자 = 내부) · 스윕 · 추세선 돌파 · 점선 EQH/EQL</span>{/if}
        {#if show.orderBlocks || show.fvg}<span class="lg"><i class="box"></i>{[show.orderBlocks ? '오더블록 실선' : null, show.fvg ? 'FVG 점선' : null].filter(Boolean).join(' · ')} · ↑ 상승 ↓ 하락</span>{/if}
        {#if show.patterns && ov?.patterns?.items}
          {#each ov.patterns.items as p (p.code)}<span class="lg"><i class="box"></i>{patternLegend(p)}</span>{/each}
        {/if}
        {#if marks.length}<span class="lg">▼ 공시 접수일</span>{/if}
        {#if hasExtended}<span class="lg"><i class="ext"></i>장외 세션(프리·애프터·주간거래 — 러너 판단 제외)</span>{/if}
        {#if view?.formingLast}<span class="lg"><i class="forming"></i>형성 중인 봉</span>{/if}
        <SourceNote lines={sourceLines} />
      </p>
    {:else}
      <p class="empty">{data.bars_blank_reason ?? '봉 없음 — 사유 미제공'}</p>
    {/if}
    {#if data.completeness === 'PARTIAL'}
      <p class="warn">{data.completeness_blank_reason ?? '일봉 색인 준비 중 — 일부 달의 봉이 빠져 있음'}</p>
    {/if}
    {#if data.unread.length}
      <p class="warn" use:tip={data.unread.join(' · ')}>읽지 못한 달·파일 {data.unread.length}건 — 그 구간의 봉은 빠져 있음</p>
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
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 6px 16px;
  }

  .tfs,
  .ovs {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .tf,
  .ov {
    padding: 2px 9px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink3);
    transition: color var(--dur-hover) var(--ease);
  }

  .tf.on,
  .ov.on {
    color: var(--ink);
    border-color: var(--ink3);
    background: var(--s2);
  }

  @media (pointer: coarse) {
    .tf,
    .ov {
      min-height: 40px;
      padding: 0 12px;
    }
  }

  .ov:disabled {
    border-style: dashed;
    cursor: not-allowed;
    opacity: 0.6;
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

  .lg i.dash {
    border-top: 1px dashed var(--ink3);
    height: 0;
  }

  .lg i.box {
    width: 10px;
    height: 8px;
    background: var(--ink3);
    opacity: 0.5;
  }

  .lg i.rbox {
    width: 10px;
    height: 8px;
    background: var(--accent);
    opacity: 0.6;
  }

  .lg i.sup {
    background: var(--level-sup, var(--ok));
  }

  .lg i.zsup,
  .lg i.zres {
    width: 12px;
    height: 8px;
    opacity: 0.45;
  }

  .lg i.zsup {
    background: var(--level-sup, var(--ok));
  }

  .lg i.zres {
    background: var(--level-res, var(--crit));
  }

  .lg i.ext {
    width: 12px;
    height: 10px;
    background: var(--accent);
    opacity: 0.25;
  }

  .lg i.forming {
    width: 8px;
    height: 10px;
    border: 1px solid var(--ink2);
    background: transparent;
  }

  .live {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 12px;
    font-size: var(--fs-13);
    color: var(--ink2);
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
    color: var(--warn);
  }

  .lg i.res {
    background: var(--level-res, var(--crit));
  }

  .empty {
    padding: 24px 0;
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .warn {
    font-size: var(--fs-12);
    color: var(--warn);
    overflow-wrap: anywhere;
  }
</style>
