<script lang="ts">
  /**
   * C 섹터 강도 — ui.sector_flow.v1. 국장 = `kr_rs.sectors` 25개(서버 순서 = RS 순위), 미장 = `us_sectors` 섹터 ETF 11개(등락률 순).
   * 통합에서는 시장마다 상위 10개만, 국장·미장 탭에서는 전체(2026-09-24 대표님 "통합에서는 섹터 상위 10개만 … 국장탭 미장탭 각각에서 전체").
   * 막대 = 받은 값의 0 기준 양방향(국장 rs_pct · 미장 change_pct), 한국 관례 색. 선도·부진은 생산자 표지(is_leading·is_lagging)만.
   * 미장은 실시간 축(live)을 그리고, 실시간 행이 없으면 그 사유와 함께 일간 축(daily)을 따로 표기한다 — 두 축을 합치지 않는다.
   * 막대를 누르면 P-07 섹터 퀵. [지도에서 보기] = 칸 머리 링크 — 흐름 지도(§5.7.2)를 보고 있던 시장(국장·미장 탭)으로 연다.
   */
  import { desk } from '../../../data/client.svelte';
  import type { KrRsSector, Row, SectorFlowData } from '../../../data/briefing';
  import { ago, kstStamp } from '../../../format';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import Absent from '../../../widgets/state/Absent.svelte';
  import { say } from '../../../glossary';
  import SkBars from '../../../widgets/skeleton/SkBars.svelte';
  import Blank from '../../../widgets/state/Blank.svelte';
  import { SECTOR_SHAPE, ZONES, sectorGroups, zoneMeta, type ZoneId } from '../board';
  import RowDefects from '../RowDefects.svelte';
  import TopicBody from '../TopicBody.svelte';
  import { numberField, stateLine, textField, type ZoneLine } from '../view';
  import Zone from '../Zone.svelte';

  let { market, folded, ontoggle }: { market: BriefMarket; folded?: boolean; ontoggle?: () => void } = $props();

  const ID: ZoneId = 'C';
  /** 통합에서 시장마다 보이는 섹터 수. */
  const TOP = 10;
  const top = <T,>(rows: T[]) => (market === 'all' ? rows.slice(0, TOP) : rows);
  const topic = $derived(desk.sectorFlow);
  const data = $derived(topic.env?.data ?? null);

  function usLine(d: SectorFlowData, nowMs: number): ZoneLine {
    const live = d.us_sectors.live;
    if (live.fetched_at) {
      const text = `미장 실시간 · 수신 ${kstStamp(live.fetched_at, nowMs)} (${ago(live.fetched_at, nowMs)})`;
      return { tone: 'ok', text, tip: `${text}${live.source ? ` · ${live.source}` : ''}` };
    }
    return { tone: 'muted', text: live.blank_reason ?? '미장 실시간 수신 시각 없음', tip: live.blank_reason ?? '' };
  }

  const meta = $derived(
    data === null ? zoneMeta(ZONES[ID]) : market === 'US' ? usLine(data, now.ms) : stateLine(data.kr_rs.state, now.ms, false),
  );

  interface Bar {
    label: string;
    value: number | null;
    mark: string | null;
    tip: string;
    open: () => void;
  }

  const fmt = (v: number | null) => (v === null ? '—' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(2)}`);

  function krBars(sectors: KrRsSector[]): Bar[] {
    return sectors.map((s) => ({
      label: s.sector,
      value: s.rs_pct,
      mark: s.is_leading ? '선도' : s.is_lagging ? '부진' : null,
      tip: `${s.rank !== null ? `${s.rank}위 · ` : ''}RS ${fmt(s.rs_pct)} · 시총가중 ${fmt(s.cap_weighted_return_pct)}% vs 시장 ${fmt(s.market_return_pct)}% · ${s.member_count ?? '—'}종목`,
      open: () => overlays.open('modal', { type: 'sector', market: 'KR', sector: s.sector }),
    }));
  }

  /** 미장 섹터 ETF — 등락률 높은 순(값 없는 행은 뒤). 순서만 바꾸고 값은 그대로. */
  function usBars(rows: Row[]): Bar[] {
    const ranked = [...rows].sort((a, b) => (numberField(b, 'change_pct') ?? -Infinity) - (numberField(a, 'change_pct') ?? -Infinity));
    return ranked.map((r, i) => {
      const symbol = textField(r, 'symbol');
      const label = textField(r, 'label') ?? symbol ?? `#${i + 1}`;
      const value = numberField(r, 'change_pct');
      return {
        label,
        value,
        mark: null,
        tip: `${symbol ?? '—'} · 등락 ${fmt(value)}%`,
        open: () => {
          if (symbol) overlays.open('modal', { type: 'sector', market: 'US', sector: symbol });
        },
      };
    });
  }

  function scale(bars: Bar[]): number {
    return Math.max(0, ...bars.map((b) => (b.value === null ? 0 : Math.abs(b.value))));
  }
</script>

<Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle} action={{ href: market === 'all' ? '/atlas/map' : `/atlas/map/${market}`, label: '지도에서 보기 →' }}>
  <TopicBody state={topic} topic="sectorFlow">
    {#snippet skeleton()}<SkBars groups={sectorGroups(market)} />{/snippet}
    {#snippet children(env)}
      {@const d = env.data}
      <div class="wrap">
        <div class="groups" class:pair={market === 'all'}>
          {#if market !== 'US'}
            {@const sectors = d.kr_rs.sectors}
            <!-- 구획이 없으면(null) "0섹터"가 아니라 "—" + 사유. -->
            {@render group(
              `국장 · RS ${sectors === null ? '—' : market === 'all' ? `상위 ${Math.min(TOP, sectors.length)} / ${sectors.length}섹터` : `${sectors.length}섹터`}${d.kr_rs.ref_date ? ` · 기준 ${d.kr_rs.ref_date}` : ''}`,
              top(krBars(sectors ?? [])),
              d.kr_rs.state.blank_reason ?? d.kr_rs.blank_reason,
              market === 'all' ? TOP : SECTOR_SHAPE.KR,
              say('status', d.kr_rs.state.health ?? d.kr_rs.state.status, '비어 있음'),
            )}
          {/if}
          {#if market !== 'KR'}
            {@const live = d.us_sectors.live}
            {@const daily = d.us_sectors.daily}
            {#if live.rows && live.rows.length > 0}
              {@render group(`미장 · 섹터 ETF ${market === 'all' ? `상위 ${Math.min(TOP, live.rows.length)} / ${live.rows.length}` : live.rows.length} · 실시간`, top(usBars(live.rows)), null, market === 'all' ? TOP : SECTOR_SHAPE.US, null)}
            {:else}
              {@render group(
                `미장 · 섹터 ETF ${daily.rows === null ? '—' : daily.rows.length} · 일간${daily.kst_date ? ` ${daily.kst_date}` : ''} (실시간 없음 — ${live.blank_reason ?? '사유 미제공'})`,
                top(usBars(daily.rows ?? [])),
                daily.blank_reason,
                market === 'all' ? TOP : SECTOR_SHAPE.US,
                null,
              )}
            {/if}
          {/if}
        </div>
        <RowDefects
          defects={d.row_defects}
          prefixes={market === 'US' ? ['$.data.us_sectors'] : market === 'KR' ? ['$.data.kr_rs'] : ['$.data.kr_rs', '$.data.us_sectors']}
        />
      </div>
    {/snippet}
  </TopicBody>
</Zone>

{#snippet group(label: string, bars: Bar[], blank: string | null, rows: number, short: string | null)}
  {@const max = scale(bars)}
  <!-- 목록 칸 높이 = 골격(생산 모양 행 수)의 높이 — 받은 행이 적어도 칸이 줄지 않는다(CLS 0). 행이 하나도 없으면 한 줄만
       (2026-10-11 D1 — 빈 막대 25개 자리 ≈ 450px 를 비워 두지 않는다. 보드는 주제가 다 온 뒤 통째로 바뀌므로 이동으로 세지 않는다). -->
  <div class="group" style:--shape-rows={rows}>
    <p class="gl">{label}</p>
    {#if bars.length === 0}
      {#if short}<Absent what={label} reason={blank} {short} />{:else}<Blank reason={blank} compact />{/if}
    {:else}
      <ul class="shape">
        {#each bars as b, i (i)}
          {@const w = max > 0 && b.value !== null ? (Math.abs(b.value) / max) * 50 : 0}
          <li>
            <button type="button" class="bar-row" onclick={b.open} use:tip={b.tip} aria-label="{b.label} {fmt(b.value)}{b.mark ? ` ${b.mark}` : ''}">
              <span class="name">{b.label}</span>
              <span class="track">
                <span class="axis"></span>
                {#if b.value !== null && w > 0}
                  <span class="fill" class:up={b.value > 0} class:down={b.value < 0} style:left={b.value >= 0 ? '50%' : `${50 - w}%`} style:width="{w}%"></span>
                {/if}
              </span>
              <span class="num tnum" class:up={b.value !== null && b.value > 0} class:down={b.value !== null && b.value < 0}>{fmt(b.value)}</span>
              {#if b.mark}<span class="mark" class:lead={b.mark === '선도'}>{b.mark}</span>{/if}
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  </div>
{/snippet}

<style>
  .wrap {
    container-type: inline-size;
  }

  .groups {
    display: grid;
    gap: 12px;
  }

  @container (min-width: 420px) {
    .groups.pair {
      grid-template-columns: repeat(2, minmax(0, 1fr));
      align-items: start;
    }
  }

  .gl {
    min-height: 18px;
    font-size: var(--fs-12);
    line-height: 1.5;
    color: var(--ink3);
  }

  ul {
    display: grid;
    align-content: start;
    gap: 2px;
  }

  /* 골격 SkBars 와 같은 식: 행 수 × 행 높이 + (행 수 − 1) × 간격 2px. */
  .shape {
    min-height: calc(var(--bar-row-h) * var(--shape-rows) + 2px * (var(--shape-rows) - 1));
  }

  .bar-row {
    position: relative;
    width: 100%;
    display: grid;
    grid-template-columns: 76px minmax(0, 1fr) 44px;
    align-items: center;
    gap: 8px;
    min-height: var(--bar-row-h);
    text-align: left;
    border-radius: 2px;
    transition: background var(--dur-hover) var(--ease);
  }

  .bar-row:hover {
    background: var(--s2);
  }

  .name {
    font-size: var(--fs-12);
    line-height: 1.25;
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .track {
    position: relative;
    height: 8px;
    border-radius: 2px;
    background: var(--s2);
  }

  .axis {
    position: absolute;
    left: 50%;
    top: -2px;
    bottom: -2px;
    width: 1px;
    background: var(--line2);
  }

  .fill {
    position: absolute;
    top: 0;
    bottom: 0;
    border-radius: 2px;
  }

  .fill.up {
    background: var(--up);
  }

  .fill.down {
    background: var(--down);
  }

  .num {
    font: 500 var(--fs-12) / 1 var(--f-mono);
    text-align: right;
    color: var(--ink2);
  }

  .num.up {
    color: var(--up);
  }

  .num.down {
    color: var(--down);
  }

  .mark {
    position: absolute;
    right: 50px;
    top: 50%;
    translate: 0 -50%;
    font-size: 10px;
    line-height: 1;
    padding: 1px 3px;
    border-radius: 2px;
    color: var(--ink2);
    background: var(--s3);
  }

  .mark.lead {
    color: var(--ink);
  }
</style>
