<script lang="ts">
  /**
   * C 시장 지도(장중) — ui.atlas_intraday.v1(시장마다 한 문서). '섹터 강도' 칸을 대신한다(2026-10-12 정민님 14:4x·15:0x —
   * 국장 섹터 RS 는 퇴역 생산자의 동결본이라 지움, docs/research/2026-10-12-briefing-split-atlas-memo.md §5).
   *
   * 2026-10-25(정민님 "시장지도는 너무 겹쳐서 깨진다" · 승인 시안 BriefPC): 섹터 → 분야 squarified 트리맵(mapLayout.ts — 절대 좌표, 칸 넓이 =
   * 분야 종목 수, 색 = 분야 등락). 작은 칸은 글자 없이 툴팁 · 누름. 칸을 누르면 지도 아래 한 줄에 그 분야(등락 · 상승/하락 수 · 표본)와
   * 오른·내린 종목, 섹터 등락 · 꼬리선이 선다(옛 막대 행의 펼침과 같은 값). 섹터 머리 툴팁 = 섹터 등락 · 원천 · 덮은 시총 · 상승/하락 수.
   * 값은 전부 백엔드 것이다 — 섹터·분야 등락(국장 = KIS 업종지수와 그 시총 가중, 미장 = SPDR 섹터 ETF · 스윕 표본의 시총 가중), 덮은 비중,
   * 상승·하락 수, 꼬리, 오른·내린 종목. 화면은 기하만 계산한다. 미장은 '상위 N 기준'을 늘 보인다(정민님 결정 ②). 분류표가 검토 전이면
   * 그 표지를 보인다(④). 정규장 밖에는 마지막 정규장 값을 그대로 두고 그렇다고 적는다(0 으로 지우지 않는다).
   */
  import { desk } from '../../../data/client.svelte';
  import type { AtlasIntradayData, IntradayField, IntradaySector } from '../../../data/atlasIntraday';
  import { ago, kstStamp } from '../../../format';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import Blank from '../../../widgets/state/Blank.svelte';
  import Mark from '../../../widgets/state/Mark.svelte';
  import Skeleton from '../../../widgets/state/Skeleton.svelte';
  import { ZONES, zoneMeta, type ZoneId } from '../board';
  import { MAP_HEAD, layoutBriefMap, tileAlpha } from '../mapLayout';
  import TopicBody from '../TopicBody.svelte';
  import type { ZoneLine } from '../view';
  import Zone from '../Zone.svelte';

  let { market, folded, ontoggle }: { market: BriefMarket; folded?: boolean; ontoggle?: () => void } = $props();

  const ID: ZoneId = 'C';
  const topic = $derived(market === 'KR' ? desk.atlasIntradayKr : desk.atlasIntradayUs);
  const topicId = $derived(market === 'KR' ? 'atlasIntradayKr' : 'atlasIntradayUs');
  const data = $derived(topic.env?.data ?? null);

  /** 누른 분야(하나만). 시장을 바꾸면 닫는다. */
  let open = $state<string | null>(null);
  $effect(() => {
    void market;
    open = null;
  });
  let width = $state(0);
  /** 지도 높이 — 넓은 칸 380 · 좁은 칸(폰) 300. */
  const height = $derived(width >= 700 ? 380 : 300);
  const layout = $derived(data && width > 0 ? layoutBriefMap(data.sectors, data.fields, { x: 0, y: 0, w: width, h: height }) : null);
  const picked = $derived(data && open ? (data.fields.find((f) => f.id === open) ?? null) : null);
  const pickedSector = $derived(data && picked?.sector ? (data.sectors.find((s) => s.id === picked.sector?.id) ?? null) : null);

  const fmt = (v: number | null) => (v === null ? '—' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(2)}%`);
  const dir = (v: number | null) => (v === null || v === 0 ? '' : v > 0 ? 'up' : 'down');

  /** 칸 바탕 — 오름 빨강 · 내림 파랑, 세기 = |등락| ÷ 3%(포화). 값 없음 = 회색 면, 보합 = 옅은 회색. */
  function bg(v: number | null): string {
    const a = tileAlpha(v);
    if (a === null || v === null) return 'var(--s2)';
    if (v === 0) return 'var(--s3)';
    return `color-mix(in srgb, var(${v > 0 ? '--up' : '--down'}) ${Math.round(a * 100)}%, var(--s1))`;
  }
  /** 진한 칸은 흰 글자(대비). */
  const strong = (v: number | null) => (tileAlpha(v) ?? 0) >= 0.5;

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
    return `${f.sector?.name ?? '분류 없음'} › ${f.name} ${fmt(f.change_pct)} · ${f.members}종목${codes}${cover}${f.blank_reason ? ` · ${f.blank_reason}` : ''} — ${d.rule.field}`;
  }

  function openSymbol(code: string) {
    overlays.open('drawer', { type: 'symbol', market, code });
  }
</script>

<!-- 폰 메인 = 가장 강한 · 약한 분야 한 줄(승인 시안 Main "시장 지도 · 분야 26"), 지도 그림은 [전체 보기] 시트 · 지도 열기. -->
<Zone id={ID} title="시장 지도 · 분야" {meta} {folded} {ontoggle} action={{ href: '/brief/map', label: '지도 열기 →' }}>
  {#snippet body(brief)}
  <TopicBody state={topic} topic={topicId}>
    {#snippet skeleton()}<Skeleton width="100%" height="300px" />{/snippet}
    {#snippet children(env)}
      {@const d = env.data}
      {#if brief}
        {@const valued = d.fields.filter((f) => f.change_pct !== null && f.members > 0).sort((a, b) => (b.change_pct ?? 0) - (a.change_pct ?? 0))}
        {#if valued.length >= 2}
          <!-- 폰 요약(2026-10-26 폰 문법) = 가장 강한 · 약한 분야 두 행(분야 | 등락, 회색 줄 = 섹터 · 순위). 지도 그림 · 범례 · 고른 분야는 시트. -->
          {@const hi = valued[0]}
          {@const lo = valued[valued.length - 1]}
          {#each [hi, lo] as f, i (f.id)}
            <PhoneRow
              title={f.name}
              line="{i === 0 ? '가장 강한 분야' : '가장 약한 분야'} · {f.sector?.name ?? '분류 없음'} · {valued.length}개 중"
              value={fmt(f.change_pct)}
              valueTone={dir(f.change_pct) === 'up' ? 'up' : dir(f.change_pct) === 'down' ? 'down' : null}
            />
          {/each}
        {:else}
          <p class="tv-one">{d.blank_reason ?? '분야 등락 값 없음'}</p>
        {/if}
      {:else}
      <div class="wrap">
        <p class="basis">
          <span>칸 크기 = 분야 종목 수 · 색 = 분야 등락</span>
          {#if d.source.stock.basis}<span use:tip={d.rule.caps}>{d.source.stock.basis}</span>{/if}
          {#if d.taxonomy_review === 'PROPOSED'}
            <Mark tone="muted" text="분류표 검토 전" label="섹터·분야 분류표" reason="섹터·분야 분류표가 검토 전 초안 — 섹터·분야 묶음이 바뀔 수 있음" />
          {/if}
          {#if d.source.stock.last_cycle && d.source.stock.last_cycle.rate_limited > 0}
            <Mark tone="warn" text="속도 제한 {d.source.stock.last_cycle.rate_limited}" label="KIS 속도 제한" reason="마지막 종목 주기에서 KIS 속도 거절 {d.source.stock.last_cycle.rate_limited}회 — 일부 값이 늦을 수 있음" />
          {/if}
        </p>
        <div class="map" bind:clientWidth={width} style:height="{height}px">
          {#if d.fields.length === 0}
            <Blank reason={d.blank_reason} compact />
          {:else if layout}
            {#each layout.blocks as b (b.sector.id)}
              {#if b.head}
                <span class="sh" style:left="{b.rect.x}px" style:top="{b.rect.y}px" style:width="{b.rect.w}px" style:height="{MAP_HEAD}px" use:tip={sectorTip(d, b.sector)}>
                  {b.sector.name} <span class="tnum {dir(b.sector.change_pct)}">{fmt(b.sector.change_pct)}</span>
                </span>
              {/if}
              {#each b.tiles as t (t.field.id)}
                {@const v = t.field.change_pct}
                <button
                  type="button"
                  class="tile"
                  class:on={open === t.field.id}
                  class:inv={strong(v)}
                  style:left="{t.rect.x}px"
                  style:top="{t.rect.y}px"
                  style:width="{t.rect.w}px"
                  style:height="{t.rect.h}px"
                  style:background={bg(v)}
                  aria-label="{b.sector.name} · {t.field.name} {fmt(v)} · {t.field.members}종목"
                  aria-pressed={open === t.field.id}
                  use:tip={fieldTip(d, t.field)}
                  onclick={() => (open = open === t.field.id ? null : t.field.id)}
                >
                  {#if t.label !== 'none'}<span class="tn">{t.field.name}</span>{/if}
                  {#if t.label === 'full'}<span class="tv tnum">{fmt(v)}</span>{/if}
                </button>
              {/each}
            {/each}
          {/if}
        </div>
        <p class="legend">
          {#each [-3, -1, 0, 1, 3] as v (v)}<span><i style:background={bg(v)}></i>{v > 0 ? '+' : v < 0 ? '−' : ''}{Math.abs(v)}%</span>{/each}
          <span><i style:background="var(--s2)"></i>값 없음</span>
          {#if layout && layout.left_out > 0}<span>종목 수 0 · 섹터 없는 분야 {layout.left_out} 제외</span>{/if}
          <span class="hint">작은 칸은 눌러서 이름 · 등락 보기</span>
        </p>
        {#if picked}
          {@const tail = pickedSector?.tail ? spark(pickedSector.tail.points) : null}
          <div class="pick" aria-live="polite">
            <p class="ph">
              <span class="pn">{picked.sector?.name ?? '분류 없음'} › {picked.name}</span>
              <span class="tnum {dir(picked.change_pct)}">{fmt(picked.change_pct)}</span>
              <span class="dim tnum">상승 {picked.adv ?? '—'} · 하락 {picked.dec ?? '—'} · 표본 {picked.priced}/{picked.members}종목</span>
              {#if pickedSector}
                <span class="dim tnum" use:tip={sectorTip(d, pickedSector)}>섹터 {fmt(pickedSector.change_pct)}</span>
                {#if tail}<svg class="tail" viewBox="0 0 56 14" width="56" height="14" aria-hidden="true"><line x1="0" x2="56" y1={tail.zero} y2={tail.zero} class="zero" /><path d={tail.d} class={dir(pickedSector.change_pct)} /></svg>{/if}
              {/if}
              {#if picked.blank_reason}<span class="dim">{picked.blank_reason}</span>{/if}
            </p>
            {#if picked.movers.up.length > 0 || picked.movers.down.length > 0}
              <p class="movers">
                {#each picked.movers.up as m (m.code)}<button type="button" class="mv up" onclick={() => openSymbol(m.code)}>{m.name} {fmt(m.change_pct)}</button>{/each}
                {#each picked.movers.down as m (m.code)}<button type="button" class="mv down" onclick={() => openSymbol(m.code)}>{m.name} {fmt(m.change_pct)}</button>{/each}
              </p>
            {:else}
              <p class="movers dim">오른 · 내린 종목 — 서버가 이 분야에 싣지 않음</p>
            {/if}
          </div>
        {/if}
      </div>
      {/if}
    {/snippet}
  </TopicBody>
  {/snippet}
</Zone>

<style>
  .wrap {
    display: grid;
    gap: 8px;
    min-width: 0;
  }

  .basis,
  .legend {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 12px;
    font-size: var(--fs-12);
    line-height: 1.5;
    color: var(--ink3);
  }

  .legend span {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .legend i {
    width: 14px;
    height: 10px;
    border-radius: 2px;
  }

  .legend .hint {
    margin-left: auto;
  }

  /* 절대 좌표 칸 — 겹치지 않는다(mapLayout.test). */
  .map {
    position: relative;
    width: 100%;
    min-width: 0;
    overflow: hidden;
  }

  .sh {
    position: absolute;
    box-sizing: border-box;
    padding: 0 4px;
    font-size: var(--fs-12);
    line-height: 18px;
    color: var(--ink2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .tile {
    position: absolute;
    box-sizing: border-box;
    display: grid;
    align-content: start;
    gap: 1px;
    padding: 4px 6px;
    overflow: hidden;
    text-align: left;
    color: var(--ink);
    border-radius: 2px;
  }

  .tile.inv {
    color: #fff;
  }

  .tile:hover,
  .tile.on {
    outline: 2px solid var(--ink);
    outline-offset: -2px;
    z-index: 1;
  }

  .tn {
    font-size: var(--fs-12);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .tv {
    font-size: 13px;
  }

  .pick {
    display: grid;
    gap: 4px;
    padding-top: 8px;
    border-top: 1px solid var(--line);
  }

  .ph {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 12px;
    font-size: var(--fs-14);
  }

  .pn {
    font-weight: 600;
  }

  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .up,
  .mv.up {
    color: var(--up);
  }

  .down,
  .mv.down {
    color: var(--down);
  }

  .movers {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    font-size: var(--fs-14);
    line-height: 1.5;
  }

  .mv {
    min-height: 32px;
  }

  .mv:hover {
    text-decoration: underline;
  }

  .tail {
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
</style>
