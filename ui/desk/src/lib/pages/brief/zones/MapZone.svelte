<script lang="ts">
  /**
   * C 시장 지도(장중) — ui.atlas_intraday.v1(시장마다 한 문서). '섹터 강도' 칸을 대신한다(2026-10-12 정민님 14:4x·15:0x —
   * 국장 섹터 RS 는 퇴역 생산자의 동결본이라 지움, docs/research/2026-10-12-briefing-split-atlas-memo.md §5).
   *
   * 섹터 → 분야 → 종목: 섹터 행(등락 높은 순 — 순서만 바꾸고 값은 그대로)을 누르면 그 섹터의 분야 행과 분야마다 오른·내린 종목이
   * 펼쳐진다. 값은 전부 백엔드 것이다 — 섹터·분야 등락(국장 = KIS 업종지수와 그 시총 가중, 미장 = SPDR 섹터 ETF · 스윕 표본의 시총
   * 가중), 덮은 비중, 상승·하락 수, 꼬리, 오른·내린 종목. 화면은 점수·순위·판정을 만들지 않는다. 미장은 '상위 N 기준'을 늘 보인다
   * (정민님 결정 ②). 분류표가 검토 전(PROPOSED)이면 그 표지를 보인다(④ — 검토는 화면이 나온 뒤).
   * 정규장 밖에는 마지막 정규장 값을 그대로 두고 그렇다고 적는다(0 으로 지우지 않는다).
   */
  import { desk } from '../../../data/client.svelte';
  import type { AtlasIntradayData, IntradayField, IntradaySector } from '../../../data/atlasIntraday';
  import { ago, kstStamp } from '../../../format';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import SkBars from '../../../widgets/skeleton/SkBars.svelte';
  import Blank from '../../../widgets/state/Blank.svelte';
  import Mark from '../../../widgets/state/Mark.svelte';
  import { ZONES, MAP_SHAPE, zoneMeta, type ZoneId } from '../board';
  import TopicBody from '../TopicBody.svelte';
  import type { ZoneLine } from '../view';
  import Zone from '../Zone.svelte';

  let { market, folded, ontoggle }: { market: BriefMarket; folded?: boolean; ontoggle?: () => void } = $props();

  const ID: ZoneId = 'C';
  const topic = $derived(market === 'KR' ? desk.atlasIntradayKr : desk.atlasIntradayUs);
  const topicId = $derived(market === 'KR' ? 'atlasIntradayKr' : 'atlasIntradayUs');
  const data = $derived(topic.env?.data ?? null);
  /** 펼친 섹터(하나만). 시장을 바꾸면 닫는다. */
  let open = $state<string | null>(null);
  $effect(() => {
    void market;
    open = null;
  });

  const fmt = (v: number | null) => (v === null ? '—' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(2)}%`);
  const dir = (v: number | null) => (v === null || v === 0 ? '' : v > 0 ? 'up' : 'down');
  const byChange = <T extends { change_pct: number | null }>(rows: readonly T[]) =>
    [...rows].sort((a, b) => (b.change_pct ?? -Infinity) - (a.change_pct ?? -Infinity));

  function line(d: AtlasIntradayData, nowMs: number): ZoneLine {
    const at = d.as_of ?? d.index_as_of;
    const stamp = at ? `${kstStamp(at, nowMs)} (${ago(at, nowMs)})` : '수신 시각 없음';
    switch (d.status) {
      case 'LIVE':
        return { tone: 'ok', text: `장중 · ${stamp}`, tip: `장중 스윕 · ${stamp} · 주기 ${d.source.stock.cadence_s}초` };
      case 'STALE':
        return { tone: 'warn', text: `지연 · ${stamp}`, tip: d.blank_reason ?? '마지막 주기가 오래됨' };
      case 'CLOSED':
        return { tone: 'muted', text: `마지막 정규장 · ${stamp}`, tip: d.blank_reason ?? '정규장 밖' };
      default:
        return { tone: 'muted', text: '값 없음', tip: d.blank_reason ?? '스윕 값 없음' };
    }
  }
  const meta = $derived(data === null ? zoneMeta(ZONES[ID]) : line(data, now.ms));

  function fieldsOf(d: AtlasIntradayData, sector: IntradaySector): IntradayField[] {
    return byChange(d.fields.filter((f) => f.sector?.id === sector.id));
  }

  function scale(rows: readonly { change_pct: number | null }[]): number {
    return Math.max(0, ...rows.map((r) => (r.change_pct === null ? 0 : Math.abs(r.change_pct))));
  }

  /** 꼬리 → 56×14 선(0 = 가운데 가로선 기준, 받은 점을 그대로 잇는다). */
  function spark(points: [number, number][]): { d: string; zero: number } | null {
    if (points.length < 2) return null;
    const xs = points.map((p) => p[0]);
    const ys = points.map((p) => p[1]);
    const [x0, x1] = [Math.min(...xs), Math.max(...xs)];
    const m = Math.max(0.01, ...ys.map((y) => Math.abs(y)));
    const X = (x: number) => (x1 === x0 ? 0 : ((x - x0) / (x1 - x0)) * 56);
    const Y = (y: number) => 7 - (y / m) * 6;
    return { d: points.map((p, i) => `${i === 0 ? 'M' : 'L'}${X(p[0]).toFixed(1)},${Y(p[1]).toFixed(1)}`).join(''), zero: 7 };
  }

  function sectorTip(d: AtlasIntradayData, s: IntradaySector): string {
    const cover = `덮은 시총 ${(s.coverage_bp / 100).toFixed(0)}%`;
    const src = s.source.kind === 'ETF' ? `섹터 ETF ${s.source.fund ?? '—'}` : `분야 ${s.fields_priced}/${s.fields} 가중`;
    const counts = s.adv !== null || s.dec !== null ? ` · 상승 ${s.adv ?? '—'} · 하락 ${s.dec ?? '—'}` : '';
    return `${s.name} ${fmt(s.change_pct)} · ${src} · ${cover}${counts}${s.blank_reason ? ` · ${s.blank_reason}` : ''} — ${d.rule.sector}`;
  }

  function fieldTip(d: AtlasIntradayData, f: IntradayField): string {
    const codes = f.codes.length > 0 ? ` · 업종 ${f.codes.map((c) => `${c.code} ${fmt(c.change_pct)}`).join(' · ')}` : '';
    const cover = f.source === 'CONSTITUENTS' ? ` · 표본 ${f.priced}/${f.members}종목 · 덮은 시총 ${(f.coverage_bp / 100).toFixed(0)}%` : '';
    return `${f.name} ${fmt(f.change_pct)}${codes}${cover}${f.blank_reason ? ` · ${f.blank_reason}` : ''} — ${d.rule.field}`;
  }

  function openSymbol(code: string) {
    overlays.open('drawer', { type: 'symbol', market, code });
  }
</script>

<Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle} action={{ href: `/atlas/map/${market}`, label: '지도 열기 →' }}>
  <TopicBody state={topic} topic={topicId}>
    {#snippet skeleton()}<SkBars groups={[{ label: market === 'KR' ? '국장 섹터' : '미장 섹터', rows: MAP_SHAPE[market] }]} />{/snippet}
    {#snippet children(env)}
      {@const d = env.data}
      {@const sectors = byChange(d.sectors)}
      {@const max = scale(sectors)}
      <div class="wrap">
        <p class="basis">
          {#if d.source.stock.basis}<span use:tip={d.rule.caps}>{d.source.stock.basis}</span>{/if}
          {#if d.taxonomy_review === 'PROPOSED'}
            <Mark tone="muted" text="분류표 검토 전" label="섹터·분야 분류표" reason="분류표(config/atlas_taxonomy.v1.json)가 검토 전 초안 — 섹터·분야 묶음이 바뀔 수 있음" />
          {/if}
          {#if d.source.stock.last_cycle && d.source.stock.last_cycle.rate_limited > 0}
            <Mark tone="warn" text="속도 제한 {d.source.stock.last_cycle.rate_limited}" label="KIS 속도 제한" reason="마지막 종목 주기에서 KIS 속도 거절(EGW00201) {d.source.stock.last_cycle.rate_limited}회 — 일부 값이 늦을 수 있음" />
          {/if}
        </p>
        {#if sectors.length === 0}
          <Blank reason={d.blank_reason} compact />
        {:else}
          <ul class="shape" style:--shape-rows={MAP_SHAPE[market]}>
            {#each sectors as s (s.id)}
              {@const w = max > 0 && s.change_pct !== null ? (Math.abs(s.change_pct) / max) * 50 : 0}
              {@const line = s.tail ? spark(s.tail.points) : null}
              <li>
                <button type="button" class="bar-row" aria-expanded={open === s.id} onclick={() => (open = open === s.id ? null : s.id)} use:tip={sectorTip(d, s)}>
                  <span class="name">{s.name}</span>
                  <span class="track">
                    <span class="axis"></span>
                    {#if s.change_pct !== null && w > 0}
                      <span class="fill {dir(s.change_pct)}" style:left={s.change_pct >= 0 ? '50%' : `${50 - w}%`} style:width="{w}%"></span>
                    {/if}
                  </span>
                  <span class="num tnum {dir(s.change_pct)}">{fmt(s.change_pct)}</span>
                  <span class="tail" aria-hidden="true">
                    {#if line}
                      <svg viewBox="0 0 56 14" width="56" height="14"><line x1="0" x2="56" y1={line.zero} y2={line.zero} class="zero" /><path d={line.d} class={dir(s.change_pct)} /></svg>
                    {/if}
                  </span>
                </button>
                {#if open === s.id}
                  {@const fields = fieldsOf(d, s)}
                  {@const fmax = scale(fields)}
                  <ul class="fields">
                    {#each fields as f (f.id)}
                      {@const fw = fmax > 0 && f.change_pct !== null ? (Math.abs(f.change_pct) / fmax) * 50 : 0}
                      <li class="field">
                        <div class="bar-row sub" use:tip={fieldTip(d, f)}>
                          <span class="name">{f.name}</span>
                          <span class="track">
                            <span class="axis"></span>
                            {#if f.change_pct !== null && fw > 0}
                              <span class="fill {dir(f.change_pct)}" style:left={f.change_pct >= 0 ? '50%' : `${50 - fw}%`} style:width="{fw}%"></span>
                            {/if}
                          </span>
                          <span class="num tnum {dir(f.change_pct)}">{fmt(f.change_pct)}</span>
                          <span class="cnt tnum">{f.adv ?? '—'}/{f.dec ?? '—'}</span>
                        </div>
                        {#if f.movers.up.length > 0 || f.movers.down.length > 0}
                          <p class="movers">
                            {#each f.movers.up as m (m.code)}
                              <button type="button" class="mv up" onclick={() => openSymbol(m.code)}>{m.name} {fmt(m.change_pct)}</button>
                            {/each}
                            {#each f.movers.down as m (m.code)}
                              <button type="button" class="mv down" onclick={() => openSymbol(m.code)}>{m.name} {fmt(m.change_pct)}</button>
                            {/each}
                          </p>
                        {/if}
                      </li>
                    {/each}
                  </ul>
                {/if}
              </li>
            {/each}
          </ul>
        {/if}
      </div>
    {/snippet}
  </TopicBody>
</Zone>

<style>
  .wrap {
    display: grid;
    gap: 6px;
    min-width: 0;
  }

  .basis {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px 10px;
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

  /* 골격 SkBars 와 같은 식: 행 수 × 행 높이 + (행 수 − 1) × 간격 2px — 섹터 행이 적게 와도 칸이 줄지 않는다(CLS 0). */
  .shape {
    min-height: calc(var(--bar-row-h) * var(--shape-rows) + 2px * (var(--shape-rows) - 1));
  }

  .bar-row {
    position: relative;
    width: 100%;
    display: grid;
    grid-template-columns: 88px minmax(0, 1fr) 56px 56px;
    align-items: center;
    gap: 8px;
    min-height: var(--bar-row-h);
    text-align: left;
    border-radius: 2px;
    transition: background var(--dur-hover) var(--ease);
  }

  button.bar-row:hover {
    background: var(--s2);
  }

  .bar-row.sub {
    padding-left: 12px;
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

  .num.up,
  .mv.up {
    color: var(--up);
  }

  .num.down,
  .mv.down {
    color: var(--down);
  }

  .cnt {
    font: 400 var(--fs-11, 11px) / 1 var(--f-mono);
    text-align: right;
    color: var(--ink3);
  }

  .tail svg {
    display: block;
    overflow: visible;
  }

  .tail .zero {
    stroke: var(--line2);
    stroke-width: 1;
  }

  .tail path {
    fill: none;
    stroke: var(--ink3);
    stroke-width: 1.25;
  }

  .tail path.up {
    stroke: var(--up);
  }

  .tail path.down {
    stroke: var(--down);
  }

  .fields {
    padding: 2px 0 6px;
  }

  .movers {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 10px;
    padding-left: 12px;
    font-size: var(--fs-12);
    line-height: 1.5;
  }

  .mv:hover {
    text-decoration: underline;
  }
</style>
