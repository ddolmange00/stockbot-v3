<script lang="ts">
  /**
   * 차트 칸(종합 · 차트 탭) — `ui.instrument_chart.v1` 봉 + 서버 겹침 값(이동평균 · 볼린저 · 매물대 · 스윙 지지/저항 · 52주 고저)
   * + 러너 레벨 + 공시 핀. 시간틀 = 일봉 · 5분봉 · 1분봉(분봉은 lake 적재 뒤에만 봉이 있고, 없으면 "분봉 적재 전" 한 줄).
   * 겹침 토글은 그릴 것만 고른다 — 값이 없는 겹침은 단추를 끄고 사유를 툴팁에. 원천 메타(읽은 달 · 스키마 · 수신 시각)는 "출처".
   */
  import type { ChartEnvelope, ChartTf } from '../../data/instrument';
  import type { FetchError } from '../../data/protocol';
  import { tip } from '../../shell/tooltip.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import CandleChart, { MA_COLORS, type Level, type Mark, type OverlayShow } from './CandleChart.svelte';
  import { overlayPrefs, toggleOverlay } from './overlayPrefs.svelte';
  import SourceNote from './SourceNote.svelte';
  import { kstShort } from './view';

  let {
    env,
    error,
    pending,
    levels = [],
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
    levels?: readonly Level[];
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
  const ov = $derived(data?.overlays ?? null);
  const shownTfs = $derived((data?.timeframes ?? []).filter((t) => t.tf === 'D1' || t.tf === 'M5' || t.tf === 'M1'));

  const TOGGLES: { key: keyof OverlayShow; label: string }[] = [
    { key: 'ma', label: '이동평균' },
    { key: 'bollinger', label: '볼린저' },
    { key: 'profile', label: '매물대' },
    { key: 'swings', label: '지지·저항' },
    { key: 'range', label: '52주 고저' },
  ];

  function unavailable(key: keyof OverlayShow): string | null {
    if (!ov) return data?.bars ? '이 응답에 겹침 값 없음' : null;
    switch (key) {
      case 'ma':
        return ov.ma.length ? null : (ov.blank_reason ?? '이동평균 값 없음');
      case 'bollinger':
        return ov.bollinger ? null : (ov.blank_reason ?? '볼린저 값 없음');
      case 'profile':
        return ov.volume_profile?.bins ? null : (ov.volume_profile?.blank_reason ?? '매물대 분포 없음');
      case 'swings':
        return ov.swings?.pivots ? null : (ov.swings?.blank_reason ?? '스윙 값 없음');
      case 'range':
        return ov.range_52w && ov.range_52w.high !== null ? null : (ov.range_52w?.blank_reason ?? '52주 범위 없음');
    }
  }

  const show = $derived<OverlayShow>({
    ma: overlayPrefs.ma && !unavailable('ma'),
    bollinger: overlayPrefs.bollinger && !unavailable('bollinger'),
    profile: overlayPrefs.profile && !unavailable('profile'),
    swings: overlayPrefs.swings && !unavailable('swings'),
    range: overlayPrefs.range && !unavailable('range'),
  });

  const sourceLines = $derived(
    data
      ? [
          data.tf === 'D1' ? `lake 완료 일봉 ${data.bar_count}봉` : `lake ${data.tf} 봉 ${data.bar_count}개`,
          data.last_trade_date ? `마지막 거래일 ${data.last_trade_date}` : null,
          data.received_at ? `수신 ${kstShort(data.received_at)}` : null,
          data.months_read.length ? `읽은 파티션 ${data.months_read.length}개` : null,
          data.schema_versions.length ? `스키마 ${data.schema_versions.join(', ')}` : null,
          ov?.rule_version ? `겹침 규칙 ${ov.rule_version}` : null,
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
            use:tip={t.tf !== 'D1' && !t.available ? t.blank_reason : null}
            onclick={() => ontf?.(t.tf as ChartTf)}
          >
            {TF_LABEL[t.tf] ?? t.tf}
          </button>
        {/each}
      </div>
      <div class="ovs" role="group" aria-label="겹쳐 그리기" hidden={!data.bars?.length}>
        {#each TOGGLES as o (o.key)}
          {@const off = unavailable(o.key)}
          <button type="button" class="ov" class:on={overlayPrefs[o.key] && !off} aria-pressed={overlayPrefs[o.key] && !off} disabled={!!off} use:tip={off} onclick={() => toggleOverlay(o.key)}>
            {o.label}
          </button>
        {/each}
      </div>
    </div>
    {#if data.bars && data.bars.length}
      <CandleChart bars={data.bars} {levels} {marks} {height} overlays={ov} {show} label="{data.symbol} {TF_LABEL[data.tf] ?? data.tf} {data.bar_count}개" {onlevel} {onmark} />
      <p class="legend">
        {#if show.ma && ov}
          {#each ov.ma as m (m.window)}<span class="lg"><i style:background={MA_COLORS[m.window] ?? 'var(--ink2)'}></i>{m.window}일</span>{/each}
        {/if}
        {#if show.bollinger}<span class="lg"><i class="dash"></i>볼린저 20·2σ</span>{/if}
        {#if show.profile && ov?.volume_profile}<span class="lg"><i class="box"></i>매물대 최근 {ov.volume_profile.bars_used}봉</span>{/if}
        {#if show.swings}<span class="lg"><i class="sup"></i>지지 <i class="res"></i>저항 · ▲▼ 확정 스윙</span>{/if}
        {#if marks.length}<span class="lg">▼ 공시 접수일</span>{/if}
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
    <Skeleton width="100%" height="{height}px" />
  {/if}
  {#if data && error}
    <ErrorState {error} {pending} onretry={onretry} compact />
  {/if}
  {#if !data && !error && !pending}<Blank reason="차트 요청 없음" compact />{/if}
</div>

<style>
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

  .lg i.sup {
    background: var(--ok);
  }

  .lg i.res {
    background: var(--crit);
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
