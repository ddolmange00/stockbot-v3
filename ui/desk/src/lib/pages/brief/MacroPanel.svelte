<script lang="ts">
  /**
   * 매크로 패널(DESK-1018 §3.5 C5 — 브리핑 › 캘린더·매크로 위 구획). 요약 한 줄(서버가 고른 칸) → 구획 넷(금리 · 환율·달러 · 변동성 ·
   * 원유 — 섹터 ETF · 국장 업종 지수는 v2 에서 브리핑 › 오늘 › 장중 섹터 강도로 옮김)을 칸마다 한 줄로: 이름 · 값 · 전 점 대비 · 20점 미니 선 · 원천·기준일·주기. 낡은 값은 점 하나
   * (`Mark`, 사유는 툴팁) — 값은 흐리게 그대로. 미 국채 곡선은 13만기 값을 한 선으로. 허용된 원천이 없는 항목은 칸이 아니라 아래 접힘
   * "화면에서 뺀 항목"에 사유와 함께(빈 칸으로 그리지 않는다).
   * DESK-1101 §5-1 · §5-10(정민님 2026-11-01): K200 옵션 구획(`K200OptionsBlock`)과 변동성 구획의 VKOSPI · K200 풋/콜 칸은 브리핑 › 파생
   * (`DerivTab`)이 정본 — 여기서는 그리지 않는다(VIX 는 매크로). 출처 문구 "한국거래소 통계정보"도 그 값과 함께 파생으로.
   * 계산·판정은 서버 몫 — 화면은 단위 표기 · 배치(선 좌표)만.
   */
  import { desk } from '../../data/client.svelte';
  import { cellsById, type MacroCell, type MacroPanelData, type MacroSection } from '../../data/macroPanel';
  import { say } from '../../glossary';
  import Sheet from '../../shell/Sheet.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import FactList, { type Fact } from '../../widgets/FactList.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import Sparkline from '../../widgets/Sparkline.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import SkTable from '../../widgets/skeleton/SkTable.svelte';
  import Mark from '../../widgets/state/Mark.svelte';
  import { DERIV_CELLS } from './derivView';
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
  /** 구획의 칸 — 파생이 정본인 칸(VKOSPI · K200 풋/콜, DESK-1101 §5-10)은 뺀다. */
  const cellsOf = (s: MacroSection) => s.cells.filter((c) => !DERIV_CELLS.includes(c.id));
  /** v2(2026-10-21 정민님): 섹터 ETF · 국장 업종 지수는 브리핑 › 오늘 › 장중 '섹터 강도'(SectorZone)로 옮겼다 — 여기서는 그리지 않는다. */
  const MOVED: readonly string[] = ['SECTOR_ETF', 'KR_SECTOR'];
  const shownSections = (data: MacroPanelData) => data.sections.filter((x) => !MOVED.includes(x.id) && cellsOf(x).length > 0);
  /**
   * 요약 줄 = 서버가 고른 칸 중 아래 구획에 이미 있는 칸을 뺀 나머지(2026-11-02 화면 점검: 같은 값을 위아래 두 번 그리던 '주요 지표' 줄).
   * 모두 아래에 있으면 요약 줄을 세우지 않는다.
   */
  const summaryIds = (data: MacroPanelData) => {
    const below = new Set(shownSections(data).flatMap((s) => cellsOf(s).map((c) => c.id)));
    return data.summary.filter((id) => !DERIV_CELLS.includes(id) && !below.has(id));
  };

  // ─── 폰(2026-10-26 폰 문법) — 지표 한 행 + 누르면 상세 시트 ───
  let picked = $state<MacroCell | null>(null);
  const valueText = (c: MacroCell) => `${fmt(c.value, c.unit)}${c.unit === 'PCT' ? '%' : c.unit === 'PCT_POINT' ? '%p' : ''}`;
  const todayText = (c: MacroCell) => (c.today?.change_pct == null ? null : `오늘 ${c.today.change_pct > 0 ? '+' : ''}${c.today.change_pct.toFixed(2)}%`);
  /** 행의 회색 한 줄 — 오늘 등락(지도 장중 스윕) · 지연(기준일) · 값 없는 까닭. 없으면 줄 없음. */
  function cellLine(c: MacroCell): string | null {
    const parts = [todayText(c), c.stale ? `지연 · 기준 ${c.date ?? '기준일 없음'}` : null, c.value === null ? '값 없음' : null];
    const line = parts.filter((x): x is string => x !== null).join(' · ');
    return line || null;
  }
  /** 서버 사유가 개발 말(원장 이름 snake_case · lake · job)이면 시트 값 자리엔 쉬운 말, 원문은 그 줄 툴팁(넓은 화면 Mark 툴팁과 같은 원문). */
  const DEV_WORDS = /[a-z0-9]_[a-z0-9]|\blake\b|\bjob\b/i;
  const plainWhy = (r: string | null | undefined, fallback: string) => (r == null ? fallback : DEV_WORDS.test(r) ? '아직 수집되지 않은 값' : r);
  /** 상세 시트의 이름–값 줄 — 표 칸 전부(값이 없으면 서버 사유). */
  function cellFacts(c: MacroCell): Fact[] {
    const out: Fact[] = [
      { label: '값', value: c.value === null ? null : valueText(c), why: plainWhy(c.value_blank_reason, '서버가 값을 싣지 않음'), hint: c.value === null ? (c.value_blank_reason ?? null) : null },
      { label: '전 점 대비', value: c.change === null ? null : changeText(c), why: plainWhy(c.change_blank_reason, '앞 점이 없어 비교하지 못함'), hint: c.change === null ? (c.change_blank_reason ?? null) : null, tone: dir(c.change) === 'up' ? 'up' : dir(c.change) === 'down' ? 'down' : null },
    ];
    if (c.today) out.push({ label: '오늘(장중)', value: todayText(c), why: plainWhy(c.today.change_pct_blank_reason, '오늘 스윕 값 없음'), hint: c.today.change_pct === null ? (c.today.change_pct_blank_reason ?? c.today.status_reason ?? null) : (c.today.status_reason ?? null) });
    out.push(
      { label: '원천', value: say('macroSource', c.source, c.source) },
      { label: '주기', value: say('macroCadence', c.cadence, c.cadence) },
      { label: '기준일', value: c.date, why: '기준일 없음' },
    );
    if (c.previous_date) out.push({ label: '앞 점', value: c.previous_date });
    if (c.stale) out.push({ label: '낡음', value: staleReason(c) });
    return out;
  }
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
      {#if viewport.narrow}
        <!-- 폰(2026-10-26 폰 문법 — 20행 × 5값 표 · "지\n수" 로 쪼개지던 단위): 지표마다 PhoneRow(이름 · 단위 | 값 · 전 점 대비),
             회색 줄 = 오늘 등락 · 지연 · 값 없는 까닭. 원천 · 주기 · 기준일 · 낡음 판정 · 20점 추이는 행을 누르면 아래 시트. -->
        {@const summary = summaryIds(data).map((id) => byId.get(id)).filter((c): c is MacroCell => c !== undefined)}
        {#if summary.length}
          <section class="psec">
            <h3 class="st">주요 지표</h3>
            {#each summary as c (c.id)}{@render cellRow(c)}{/each}
          </section>
        {/if}
        {#each shownSections(data) as s (s.id)}
          <section class="psec">
            <h3 class="st">{say('macroSection', s.id, s.id)}</h3>
            {#each cellsOf(s) as c (c.id)}{@render cellRow(c)}{/each}
            {#if s.id === 'RATES'}
              {@const curve = curvePath(data, 200, 44)}
              {#if curve}
                <div class="curve">
                  <span class="k">미 국채 곡선 · {say('macroSource', data.curve.source)}</span>
                  <svg viewBox="-4 0 208 44" preserveAspectRatio="none" role="img" aria-label="미 국채 수익률 곡선 1개월–30년">
                    <path d={curve.d} vector-effect="non-scaling-stroke" />
                    {#each curve.dots as p (p.label)}<circle cx={p.x} cy={p.y} r="1.6"><title>{p.label}</title></circle>{/each}
                  </svg>
                </div>
              {/if}
            {/if}
          </section>
        {/each}
      {:else}
      {#if summaryIds(data).length}
      <p class="summary">
        {#each summaryIds(data) as id (id)}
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
      {/if}

      <div class="grid">
        <!-- 칸이 없는 구획은 세우지 않는다 · 수집 전 항목 목록("화면에서 뺀 항목 n개")도 화면에 두지 않는다(2026-10-26 정민님 폰 점검). -->
        {#each shownSections(data) as s (s.id)}
          <div class="sec">
            <h3 class="st">{say('macroSection', s.id, s.id)}</h3>
            {#if cellsOf(s).length > 0}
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
              {#if curve}
                <div class="curve">
                  <span class="k">미 국채 곡선 · {say('macroSource', data.curve.source)}</span>
                  <svg viewBox="-4 0 208 44" preserveAspectRatio="none" role="img" aria-label="미 국채 수익률 곡선 1개월–30년">
                    <path d={curve.d} vector-effect="non-scaling-stroke" />
                    {#each curve.dots as p (p.label)}<circle cx={p.x} cy={p.y} r="1.6"><title>{p.label}</title></circle>{/each}
                  </svg>
                </div>
              {/if}
            {/if}
          </div>
        {/each}
      </div>
      {/if}

    {/snippet}
  </TopicBody>
  </div>
</section>

{#snippet cellRow(c: MacroCell)}
  <PhoneRow
    title={nameOf(c)}
    aside={c.unit !== 'PCT' && c.unit !== 'PCT_POINT' && unitText(c.unit) ? unitText(c.unit) : null}
    line={cellLine(c)}
    value={c.value === null ? null : valueText(c)}
    valueTone={dir(c.change) === 'up' ? 'up' : dir(c.change) === 'down' ? 'down' : null}
    note={c.change === null ? null : changeText(c)}
    label="{nameOf(c)} — 누르면 원천 · 기준 · 20점 추이"
    onopen={() => (picked = c)}
  />
{/snippet}

<!-- 폰 지표 상세 시트 — 표의 나머지 칸(원천 · 주기 · 기준일 · 앞 점 · 낡음 판정 · 오늘) + 20점 추이. 넓은 화면에는 세우지 않는다. -->
{#if viewport.narrow}
<Sheet open={picked !== null} onclose={() => (picked = null)} label={picked ? nameOf(picked) : '지표'}>
  {#snippet head()}<h2 class="sh">{picked ? nameOf(picked) : ''}</h2>{/snippet}
  {#if picked}
    {@const c = picked}
    <div class="sb">
      <FactList label="{nameOf(c)} 상세" facts={cellFacts(c)} />
      {#if c.points.length >= 2}
        <figure class="spark">
          <figcaption>최근 {c.points.length}점</figcaption>
          <Sparkline points={c.points} height={96} label={`${nameOf(c)} 최근 ${c.points.length}점`} />
        </figure>
      {/if}
    </div>
  {/if}
</Sheet>
{/if}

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
  .u {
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
  /* 폰 지표 묶음 · 상세 시트(넓은 화면에서는 그려지지 않는다). */
  .psec + .psec {
    margin-top: 24px;
  }
  .psec .st {
    margin: 0 0 2px;
    font-size: var(--fs-aux);
    font-weight: 400;
    color: var(--ink3);
  }
  .sh {
    font-size: var(--fs-h2);
    font-weight: 600;
  }
  .sb {
    padding: 0 16px 24px;
  }
  .spark {
    margin: 16px 0 0;
  }
  .spark figcaption {
    margin-bottom: 6px;
    font-size: var(--fs-aux);
    color: var(--ink3);
  }
  /* 폰 — 안쪽 높이 고정(72vh 상자 안 스크롤)을 풀고 페이지째 내린다, 보조 글자 13px 이상. */
  @media (max-width: 760px) {
    .macro {
      --fs-12: var(--fs-aux);
    }
    .grid {
      grid-template-columns: 1fr;
    }
    .sp {
      width: 48px;
    }
  }
</style>
