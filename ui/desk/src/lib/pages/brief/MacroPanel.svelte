<script lang="ts">
  /**
   * 매크로 패널(DESK-1018 §3.5 C5 — 브리핑 › 캘린더·매크로 위 구획). 요약 한 줄(서버가 고른 칸) → 구획 넷(금리 · 환율·달러 · 변동성 ·
   * 원유 — 섹터 ETF · 국장 업종 지수는 v2 에서 브리핑 › 오늘 › 장중 섹터 강도로 옮김)을 칸마다 한 줄로: 이름 · 값 · 전 점 대비 · 20점 미니 선 · 원천·기준일·주기. 낡은 값은 점 하나
   * (`Mark`, 사유는 툴팁) — 값은 흐리게 그대로. 미 국채 곡선은 13만기 값을 한 선으로. 허용된 원천이 없는 항목은 칸이 아니라 아래 접힘
   * "화면에서 뺀 항목"에 사유와 함께(빈 칸으로 그리지 않는다). 구획 아래 K200 옵션 구획(KRX 일별 — 풋/콜 · 월물별 등가격 IV ·
   * 최대 미결제 행사가, 출처 "한국거래소 통계정보", `K200OptionsBlock`).
   * 계산·판정은 서버 몫 — 화면은 단위 표기 · 배치(선 좌표)만.
   */
  import { desk } from '../../data/client.svelte';
  import { cellsById, type MacroCell, type MacroPanelData, type MacroSection } from '../../data/macroPanel';
  import { say } from '../../glossary';
  import { tip } from '../../shell/tooltip.svelte';
  import Sparkline from '../../widgets/Sparkline.svelte';
  import SkTable from '../../widgets/skeleton/SkTable.svelte';
  import Mark from '../../widgets/state/Mark.svelte';
  import K200OiTop from './K200OiTop.svelte';
  import K200OptionsBlock from './K200OptionsBlock.svelte';
  import TopicBody from './TopicBody.svelte';

  const topic = $derived(desk.macroPanel);
  const SK_COLUMNS = [{ label: '칸' }, { label: '값', width: '88px', align: 'end' as const }, { label: '전 점 대비', width: '120px', align: 'end' as const }, { label: '오늘', width: '72px', align: 'end' as const }, { label: '20점', width: '72px' }];

  const DIGITS: Record<string, number> = { PCT: 3, PCT_POINT: 3, RATIO: 2, INDEX: 2, PRICE: 2, KRW_PER_USD: 1, USD_PER_EUR: 4, JPY_PER_USD: 2, CNY_PER_USD: 4, USD_PER_BBL: 2 };
  const digits = (unit: string) => DIGITS[unit] ?? 2;
  const fmt = (v: number | null, unit: string) => (v === null ? '—' : v.toLocaleString('ko-KR', { minimumFractionDigits: digits(unit), maximumFractionDigits: digits(unit) }));
  const signed = (v: number | null, unit: string) => (v === null ? '—' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toLocaleString('ko-KR', { minimumFractionDigits: digits(unit), maximumFractionDigits: digits(unit) })}`);
  const dir = (v: number | null) => (v === null || v === 0 ? '' : v > 0 ? 'up' : 'down');
  const unitText = (unit: string) => (unit === 'PRICE' ? '' : say('macroUnit', unit, unit));
  const nameOf = (c: MacroCell) => (c.kind === 'D1_LANE' ? (c.name ?? c.id) : say('macroItem', c.id, c.id));
  const changeText = (c: MacroCell) => {
    if (c.change === null) return '—';
    const unit = c.unit === 'PCT' ? 'PCT_POINT' : c.unit;
    const base = `${signed(c.change, unit)}${c.unit === 'PCT' || c.unit === 'PCT_POINT' ? '%p' : ''}`;
    return c.change_pct === null ? base : `${base} (${c.change_pct > 0 ? '+' : ''}${c.change_pct.toFixed(2)}%)`;
  };
  const sourceLine = (c: MacroCell) =>
    `${say('macroSource', c.source, c.source)} · ${say('macroCadence', c.cadence, c.cadence)}${c.date ? ` · 기준 ${c.date}` : ''}${c.previous_date ? ` (앞 점 ${c.previous_date})` : ''}${c.stale_rule ? ` · 낡음 판정: ${say('macroStaleRule', c.stale_rule, c.stale_rule)}` : ''}`;
  const staleReason = (c: MacroCell) =>
    `${c.date ?? '기준일 없음'} 값 — ${say('macroStaleRule', c.stale_rule, c.stale_rule ?? '판정 규칙 없음')}${c.benchmark ? `(기준 ${c.benchmark.id} ${c.benchmark.date})` : ''}`;

  /** 곡선 선 좌표(만기 순서 등간격 — 배치 기하만). */
  function curvePath(data: MacroPanelData, w: number, h: number): { d: string; dots: { x: number; y: number; label: string }[] } | null {
    const pts = data.curve.tenors.filter((t) => t.value !== null);
    if (pts.length < 2) return null;
    const vals = pts.map((t) => t.value as number);
    const lo = Math.min(...vals);
    const hi = Math.max(...vals);
    const span = hi - lo || 1;
    const step = w / (pts.length - 1);
    const dots = pts.map((t, i) => ({ x: i * step, y: h - 4 - (((t.value as number) - lo) / span) * (h - 8), label: `${tenorText(t.months)} ${fmt(t.value, 'PCT')}%${t.date ? ` · ${t.date}` : ''}` }));
    return { d: dots.map((p, i) => `${i === 0 ? 'M' : 'L'}${p.x.toFixed(1)} ${p.y.toFixed(1)}`).join(' '), dots };
  }
  const tenorText = (months: number) => (months < 12 ? `${months}개월` : `${months / 12}년`);
  const cellsOf = (s: MacroSection) => s.cells;
  /** v2(2026-10-21 정민님): 섹터 ETF · 국장 업종 지수는 브리핑 › 오늘 › 장중 '섹터 강도'(SectorZone)로 옮겼다 — 여기서는 그리지 않는다. */
  const MOVED: readonly string[] = ['SECTOR_ETF', 'KR_SECTOR'];
</script>

<section class="macro" aria-labelledby="macro-title">
  <h2 id="macro-title" class="mt">매크로</h2>
  <!-- 높이 고정(안에서 세로 스크롤) — 골격 → 값으로 바뀌어도 아래 달력이 움직이지 않게(§2.2 CLS 0). -->
  <div class="body">
  <TopicBody state={topic} topic="macroPanel">
    {#snippet skeleton()}
      <SkTable caption="매크로 — 금리 · 환율·달러 · 변동성 · 원유" columns={SK_COLUMNS} rows={8} />
    {/snippet}
    {#snippet children(env)}
      {@const data = env.data}
      {@const byId = cellsById(data)}
      <p class="summary">
        {#each data.summary as id (id)}
          {@const c = byId.get(id)}
          {#if c}
            <span class="fact" use:tip={sourceLine(c)}>
              <span class="k">{nameOf(c)}</span>
              <b class="tnum" class:dim={c.stale === true}>{fmt(c.value, c.unit)}{c.unit === 'PCT' || c.unit === 'PCT_POINT' ? (c.unit === 'PCT' ? '%' : '%p') : ''}</b>
              <span class="tnum {dir(c.change)}">{changeText(c)}</span>
              {#if c.value === null}<Mark reason={c.value_blank_reason ?? '값 없음'} tone="muted" label={nameOf(c)} />{:else if c.stale}<Mark reason={staleReason(c)} label={nameOf(c)} />{/if}
            </span>
          {/if}
        {/each}
      </p>

      <div class="grid">
        {#each data.sections.filter((x) => !MOVED.includes(x.id)) as s (s.id)}
          <div class="sec">
            <h3 class="st">{say('macroSection', s.id, s.id)}</h3>
            {#if s.cells.length === 0}
              <p class="dim">{s.blank_reason ?? '칸 없음'}</p>
            {:else}
              <div class="rows">
              <table>
                <tbody>
                  {#each cellsOf(s) as c (c.id)}
                    <tr>
                      <th scope="row" use:tip={sourceLine(c)}>
                        {nameOf(c)}
                        {#if c.unit !== 'PCT' && c.unit !== 'PCT_POINT' && unitText(c.unit)}<span class="u">{unitText(c.unit)}</span>{/if}
                      </th>
                      <td class="tnum v" class:dim={c.stale === true}>
                        {#if c.value === null}
                          <Mark reason={c.value_blank_reason ?? '값 없음'} tone="muted" label={nameOf(c)} text="없음" />
                        {:else}
                          {fmt(c.value, c.unit)}{c.unit === 'PCT' ? '%' : c.unit === 'PCT_POINT' ? '%p' : ''}
                          {#if c.stale}<Mark reason={staleReason(c)} label={nameOf(c)} />{/if}
                        {/if}
                      </td>
                      <td class="tnum ch {dir(c.change)}" use:tip={c.change === null ? (c.change_blank_reason ?? null) : null}>{changeText(c)}</td>
                      {#if c.today}
                        <td class="tnum td {dir(c.today.change_pct)}" use:tip={c.today.change_pct === null ? (c.today.change_pct_blank_reason ?? null) : `오늘(지도 장중 스윕${c.today.status ? ` · ${c.today.status}` : ''})${c.today.status_reason ? ` — ${c.today.status_reason}` : ''}`}>
                          {c.today.change_pct === null ? '—' : `오늘 ${c.today.change_pct > 0 ? '+' : ''}${c.today.change_pct.toFixed(2)}%`}
                        </td>
                      {:else}
                        <td class="td"></td>
                      {/if}
                      <td class="sp"><Sparkline points={c.points} height={20} label={`${nameOf(c)} 최근 ${c.points.length}점`} /></td>
                    </tr>
                  {/each}
                </tbody>
              </table>
              </div>
            {/if}
            {#if s.id === 'RATES'}
              {@const curve = curvePath(data, 200, 44)}
              <div class="curve">
                <span class="k">미 국채 곡선 · {say('macroSource', data.curve.source)}</span>
                {#if curve}
                  <svg viewBox="-4 0 208 44" preserveAspectRatio="none" role="img" aria-label="미 국채 수익률 곡선 1개월–30년">
                    <path d={curve.d} vector-effect="non-scaling-stroke" />
                    {#each curve.dots as p (p.label)}<circle cx={p.x} cy={p.y} r="1.6"><title>{p.label}</title></circle>{/each}
                  </svg>
                {:else}
                  <span class="dim">만기 값이 둘 미만 — {data.curve.tenors.find((t) => t.value === null)?.value_blank_reason ?? '곡선 없음'}</span>
                {/if}
              </div>
            {/if}
            {#if s.id === 'VOLATILITY'}<p class="note">{data.rules.krx_label ?? ''}</p>{/if}
          </div>
        {/each}
      </div>

      <K200OptionsBlock k={data.k200_options} rule={data.rules.k200_options ?? null} />
      <K200OiTop k={data.k200_options} />

      {#if data.omitted.length > 0}
        <details class="omit">
          <summary>화면에서 뺀 항목 {data.omitted.reduce((n, m) => n + m.items.length, 0)}개 — 허용된 원천 없음 · 수집 전</summary>
          <ul>
            {#each data.omitted as m, i (i)}
              <li><b>{m.items.map((x) => say('macroOmittedItem', x, x)).join(' · ')}</b> — {m.reason}</li>
            {/each}
          </ul>
        </details>
      {/if}
    {/snippet}
  </TopicBody>
  </div>
</section>

<style>
  .macro {
    margin-bottom: var(--sp-24);
  }
  /* TERDIEN 시안: 안쪽 스크롤 상자 없이 펼친다(K200 옵션 블록이 상자 밑에 숨지 않게). */
  .body {
    min-width: 0;
  }
  .mt {
    font-size: var(--fs-h2);
    margin: 0 0 var(--sp-8);
  }
  .summary {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-4) var(--sp-16);
    margin: 0 0 var(--sp-12);
    font-size: var(--fs-13);
  }
  .fact {
    display: inline-flex;
    gap: var(--sp-4);
    align-items: baseline;
  }
  .k,
  .u,
  .note {
    color: var(--ink3);
    font-size: var(--fs-12);
  }
  .u {
    margin-left: var(--sp-4);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(340px, 1fr));
    gap: var(--sp-16) var(--sp-24);
  }
  .st {
    font-size: var(--fs-13);
    color: var(--ink2);
    margin: 0 0 var(--sp-4);
    font-weight: 600;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-13);
  }
  tr {
    border-bottom: 1px solid var(--line);
  }
  th {
    text-align: left;
    font-weight: 400;
    padding: 3px var(--sp-8) 3px 0;
  }
  td {
    padding: 3px var(--sp-4);
    white-space: nowrap;
  }
  .v,
  .ch,
  .td {
    text-align: right;
  }
  .sp {
    width: 72px;
    color: var(--ink2);
  }
  .dim {
    color: var(--ink3);
  }
  .curve {
    margin-top: var(--sp-8);
  }
  .curve svg {
    display: block;
    width: 100%;
    height: 44px;
    overflow: visible;
  }
  .curve path {
    fill: none;
    stroke: var(--ink2);
    stroke-width: 1.2;
  }
  .curve circle {
    fill: var(--ink);
  }
  .omit {
    margin-top: var(--sp-16);
    font-size: var(--fs-12);
    color: var(--ink3);
  }
  .omit ul {
    margin: var(--sp-4) 0 0;
    padding-left: var(--sp-16);
  }
  @media (max-width: 760px) {
    .body {
      height: 72vh;
    }
    .grid {
      grid-template-columns: 1fr;
    }
    .sp {
      width: 48px;
    }
  }
</style>
