<script lang="ts">
  /**
   * 회사순위 판(2026-10-21 정보구조 v2 · 시안 V2StockRank) — 지금 있는 원천 = 팩터 스크린(`ui.screener.v1` factor_screen, 가치 · 품질 · 모멘텀 백분위
   * 가중 복합 점수 — 러너는 읽지 않음). 시안의 판정 A/B/C · 지금/곧 자리 · 러너 연결 · 순위 변화 · 근거 표(수주 · 수출 · 수급)는 QUALITY-LIST 계약인데
   * 백엔드가 없다(`quality_list` 코드 0건) — 지어내지 않고 맨 위 한 줄로 까닭을 적는다.
   * 섹터 묶음 = 서버 행의 `sector` 그대로(순서 = 그 섹터 회사 수 — 섹터 강도 순은 이 응답에 없음), 묶음 안 = 서버 순위(position) 순.
   */
  import type { CoreRow, FactorScreen } from '../../data/discover';
  import { analysisPath, tabPath } from '../../nav';
  import { router } from '../../router.svelte';
  import Term from '../../widgets/Term.svelte';
  import { countText, scoreText } from './view';

  let { f, market }: { f: FactorScreen; market: 'KR' | 'US' } = $props();

  const STEP = 10;
  /** 섹터 칸이 null 이거나 빈 글자인 행의 묶음 이름 — 빈 이름 묶음(정민님 10-21 화면 "1개 아이티센글로벌")을 만들지 않는다. */
  const NO_SECTOR = '업종 미분류';
  const sectorOf = (r: CoreRow): string => r.sector?.trim() || NO_SECTOR;
  const groups = $derived.by(() => {
    const by = new Map<string, CoreRow[]>();
    for (const r of f.rows) {
      const k = sectorOf(r);
      by.set(k, [...(by.get(k) ?? []), r]);
    }
    return [...by.entries()]
      .map(([name, rows]) => ({
        name,
        rows: [...rows].sort((a, b) => (a.position ?? Infinity) - (b.position ?? Infinity)),
        // 미분류 묶음의 까닭 = 행이 실어 온 업종 결측 사유(서버 코드 그대로, 사전 말로).
        why: name === NO_SECTOR ? (rows.flatMap((r) => r.blank_reasons).find((b) => b.includes('sector')) ?? null) : null,
      }))
      .sort((a, b) => b.rows.length - a.rows.length || a.name.localeCompare(b.name));
  });
  const maxCount = $derived(Math.max(1, ...groups.map((g) => g.rows.length)));
  let open = $state<Record<string, boolean>>({});
  let more = $state<Record<string, number>>({});
  let pickedKey = $state<string | null>(null);
  let shownFor = '';
  $effect.pre(() => {
    const k = `${market}/${f.trading_date}`;
    if (k === shownFor) return;
    shownFor = k;
    open = Object.fromEntries(groups.slice(0, 2).map((g) => [g.name, true]));
    more = {};
    pickedKey = groups[0]?.rows[0]?.symbol ?? null;
  });
  const picked = $derived(pickedKey ? (f.rows.find((r) => r.symbol === pickedKey) ?? null) : null);

  const num = (o: Readonly<Record<string, unknown>> | null | undefined, ...keys: string[]): number | null => {
    for (const k of keys) {
      const v = o?.[k];
      if (typeof v === 'number' && Number.isFinite(v)) return v;
    }
    return null;
  };
  /** 행의 근거 칩 — 서버 팩터군 점수(가치 · 품질 · 모멘텀) 그대로. 품질 키는 시장마다 이름이 다르다(미장 quality · 국장 quality_proxy). */
  function chips(r: CoreRow): { t: string; v: number }[] {
    const fam = r.family_scores;
    const out: { t: string; v: number }[] = [];
    const add = (t: string, v: number | null) => v !== null && out.push({ t, v });
    add('가치', num(fam, 'value'));
    add('품질', num(fam, 'quality', 'quality_proxy'));
    add('모멘텀', num(fam, 'momentum'));
    return out;
  }
  const sectorId = (name: string) => `rank-${market}-${encodeURIComponent(name)}`;
</script>

<section class="rb" aria-label="회사순위">
  <p class="sum">
    {market === 'KR' ? '국장' : '미장'} <b class="tnum">{countText(f.ranked_count)}</b>개 회사
    <span class="sub">· 섹터 {groups.length}개 · 유니버스 {countText(f.universe_count)} · 등재일 {f.trading_date ?? '—'}</span>
  </p>
  <p class="gap"><b>아직 없음</b> — 판정 A/B/C · 지금 자리/곧 자리 · 러너 후보 연결 · 순위 변화 · 근거 표(수주 · 수출 · 수급). 점수 = 가치 · 품질 · 모멘텀 백분위 가중평균(0–100, 기대수익률 아님).</p>

  <div class="dist" aria-label="섹터별 회사 수">
    {#each groups as g (g.name)}
      <a class="di" href="#{sectorId(g.name)}" onclick={() => (open = { ...open, [g.name]: true })}>
        <span>{g.name}</span>
        <span class="tnum c">{g.rows.length}</span>
        <span class="bar" aria-hidden="true"><i style:width="{(g.rows.length / maxCount) * 100}%"></i></span>
      </a>
    {/each}
  </div>
  <p class="lg">막대 길이 = 섹터 회사 수 · 섹터 순서 = 회사 수(섹터 강도 순은 이 응답에 없음)</p>

  <div class="split">
    <div class="list">
      {#each groups as g (g.name)}
        {@const isOpen = !!open[g.name]}
        {@const lim = more[g.name] ?? STEP}
        <section class="gsec" id={sectorId(g.name)} aria-label={g.name}>
          <button type="button" class="gh" aria-expanded={isOpen} onclick={() => (open = { ...open, [g.name]: !isOpen })}>
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" style:transform={isOpen ? 'rotate(90deg)' : null}><path d="M9 6l6 6-6 6" /></svg>
            <span class="gname">{g.name}</span>
            {#if g.why}<span class="gwhy"><Term domain="coreBlank" code={g.why} /></span>{/if}
            <span class="tnum cnt">{g.rows.length}개</span>
            {#if !isOpen}<span class="pv">{g.rows.slice(0, 3).map((r) => r.name ?? r.symbol).join(' · ')}</span>{/if}
          </button>
          {#if isOpen}
            <div class="tb" aria-label="{g.name} 순위">
              <div class="th" aria-hidden="true"><span class="r">순위</span><span>회사</span><span>핵심 근거</span><span class="r">점수</span><span>표지 · 결측</span></div>
              {#each g.rows.slice(0, lim) as r, i (`${r.symbol}-${i}`)}
                <button type="button" class="rw" aria-pressed={pickedKey === r.symbol} onclick={() => (pickedKey = r.symbol)}>
                  <span class="r tnum">{r.position ?? '—'}</span>
                  <span class="co"><span class="nm">{r.name ?? r.symbol ?? '이름 없음'}</span><span class="code">{r.symbol}</span></span>
                  <span class="chips">{#each chips(r) as c (c.t)}<span class="ec tnum">{c.t} {scoreText(c.v)}</span>{/each}</span>
                  <span class="r tnum sc">{scoreText(r.composite_score)}</span>
                  <span class="fl">
                    {#each r.flags as fl, j (fl)}{j > 0 ? ' · ' : ''}<Term domain="coreFlag" code={fl} />{/each}
                    {#if r.blank_reasons.length}{r.flags.length ? ' · ' : ''}{#each r.blank_reasons as b, j (b)}{j > 0 ? ' · ' : ''}<Term domain="coreBlank" code={b} />{/each}{/if}
                  </span>
                </button>
              {/each}
            </div>
            {#if g.rows.length > lim}
              <button type="button" class="more" onclick={() => (more = { ...more, [g.name]: lim + STEP })}>더 보기 · {g.rows.length - lim}개 남음</button>
            {/if}
          {/if}
        </section>
      {/each}
    </div>

    {#if picked}
      <aside class="pane" aria-label="근거 상세">
        <div class="ph"><span class="pn">{picked.name ?? picked.symbol}</span><span class="code">{picked.symbol}</span></div>
        <p class="sub">{sectorOf(picked)} · 순위 <b class="tnum">{picked.position ?? '—'}</b> · 복합 점수 <b class="tnum">{scoreText(picked.composite_score)}</b></p>
        <h3>팩터군 점수</h3>
        {#each chips(picked) as c (c.t)}
          <div class="kv"><span class="k">{c.t}</span><span class="tnum">{scoreText(c.v)}</span></div>
        {:else}
          <p class="none">팩터군 점수 없음 — {picked.blank_reason ?? '서버가 이 행에 팩터군 점수를 싣지 않음'}</p>
        {/each}
        {#if picked.axis_percentiles}
          <h3>축 백분위</h3>
          {#each Object.entries(picked.axis_percentiles).filter(([, v]) => typeof v === 'number') as [k, v] (k)}
            <div class="kv"><span class="k"><Term domain="factorFamily" code={k} /></span><span class="tnum">{scoreText(v as number)}</span></div>
          {/each}
        {/if}
        <h3>자리 · 러너</h3>
        <p class="none">아직 없음 — 셋업 진입선 거리 · 러너 후보 상태는 종목분석의 셋업 칸에서 봄.</p>
        {#if picked.symbol}
          <p class="links"><a class="lk" href={router.href(analysisPath(market, picked.symbol, 'chart'))}>종목분석 →</a><a class="lk" href={router.href(tabPath('auto', 'setups'))}>셋업 보드 →</a></p>
        {/if}
      </aside>
    {/if}
  </div>
</section>

<style>
  .rb {
    display: grid;
    gap: 8px;
    min-width: 0;
  }

  .sum {
    font-size: var(--fs-16);
  }

  .sum b {
    font-weight: 700;
  }

  .sub {
    color: var(--ink2);
    font-size: var(--fs-14);
  }

  .gap {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .gap b {
    font-weight: 500;
    color: var(--ink2);
  }

  .dist {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
    gap: 2px 24px;
    margin-top: 6px;
  }

  .di {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 40px 80px;
    gap: 8px;
    align-items: center;
    min-height: 28px;
    font-size: var(--fs-14);
    color: var(--ink);
    text-decoration: none;
  }

  .di:hover {
    color: var(--pt);
  }

  .di .c {
    text-align: right;
    color: var(--ink2);
  }

  .bar {
    height: 6px;
    border-radius: 3px;
    background: var(--s2);
    overflow: hidden;
  }

  .bar i {
    display: block;
    height: 100%;
    background: var(--ink3);
  }

  .lg {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .split {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 340px;
    gap: 0 32px;
    align-items: start;
    margin-top: 8px;
  }

  @media (max-width: 1100px) {
    .split {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  .list {
    min-width: 0;
  }

  .gsec {
    border-top: 1px solid var(--line);
  }

  .gh {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    min-height: 44px;
    text-align: left;
  }

  .gh svg {
    color: var(--ink3);
    transition: transform var(--dur-hover) var(--ease);
  }

  .gname {
    font-size: var(--fs-15);
    font-weight: 600;
  }

  .cnt {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .pv {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .th,
  .rw {
    display: grid;
    grid-template-columns: 48px minmax(140px, 1.2fr) minmax(0, 1.6fr) 64px minmax(0, 1fr);
    gap: 0 14px;
    align-items: center;
    width: 100%;
    text-align: left;
  }

  .th {
    padding: 4px 8px;
    font-size: var(--fs-12);
    color: var(--ink3);
    border-bottom: 1px solid var(--line);
  }

  .rw {
    min-height: 44px;
    padding: 4px 8px;
    border-radius: 6px;
    font-size: var(--fs-14);
  }

  .rw:hover,
  .rw[aria-pressed='true'] {
    background: var(--s2);
  }

  .r {
    text-align: right;
  }

  .co {
    display: grid;
    min-width: 0;
    line-height: 1.35;
  }

  .nm {
    font-weight: 600;
  }

  .code {
    font-family: var(--f-mono);
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .ec {
    height: 24px;
    padding: 0 8px;
    display: inline-flex;
    align-items: center;
    border-radius: 4px;
    background: var(--s2);
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .sc {
    font-weight: 500;
  }

  .fl {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .more {
    margin: 6px 8px 10px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .more:hover {
    color: var(--ink);
  }

  .pane {
    display: grid;
    gap: 4px;
    min-width: 0;
    padding-left: 24px;
    border-left: 1px solid var(--line);
  }

  @media (max-width: 1100px) {
    .pane {
      padding: 16px 0 0;
      border-left: 0;
      border-top: 1px solid var(--line);
    }
  }

  .ph {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }

  .pn {
    font-size: var(--fs-18);
    font-weight: 600;
  }

  .pane h3 {
    margin: 12px 0 2px;
    font-size: var(--fs-14);
    font-weight: 600;
  }

  .kv {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 5px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  .kv .k {
    color: var(--ink2);
  }

  .none {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .links {
    display: flex;
    gap: 18px;
    margin-top: 10px;
  }

  .lk {
    font-size: var(--fs-13);
    color: var(--ink2);
    text-decoration: none;
  }

  .lk:hover {
    color: var(--pt);
  }

  .gwhy {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  /* 폰(≤ 760px): 다섯 칸 표를 접지 않고 한 회사 = 한 줄 묶음으로 — [순위 · 이름 코드 · 점수] / 근거 칩 / 표지·결측(흐림). */
  @media (max-width: 760px) {
    .sum {
      font-size: var(--fs-15);
    }

    .sub {
      font-size: var(--fs-13);
    }

    .gap {
      font-size: var(--fs-12);
      line-height: 1.4;
    }

    .dist {
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: 0 16px;
      margin-top: 2px;
    }

    .di {
      grid-template-columns: minmax(0, 1fr) auto 32px;
      gap: 6px;
      min-height: 26px;
      font-size: var(--fs-13);
    }

    .di span:first-child {
      overflow-wrap: anywhere;
    }

    .bar {
      height: 4px;
    }

    .lg {
      display: none;
    }

    .gh {
      gap: 8px;
      min-height: 40px;
      flex-wrap: wrap;
      row-gap: 0;
      padding: 4px 0;
    }

    .gname {
      font-size: var(--fs-14);
    }

    .pv {
      flex-basis: 100%;
      padding-left: 22px;
      font-size: var(--fs-12);
    }

    .th {
      display: none;
    }

    .rw {
      grid-template-columns: 26px minmax(0, 1fr) auto;
      grid-template-areas:
        'r co sc'
        '. ch ch'
        '. fl fl';
      gap: 2px 8px;
      align-items: baseline;
      min-height: 0;
      padding: 7px 4px;
      border-radius: 4px;
      border-bottom: 1px solid var(--line);
      font-size: var(--fs-14);
    }

    .rw > .r:first-child {
      grid-area: r;
      font-size: var(--fs-12);
      color: var(--ink3);
    }

    .co {
      grid-area: co;
      display: flex;
      flex-wrap: wrap;
      align-items: baseline;
      gap: 0 6px;
    }

    .sc {
      grid-area: sc;
      font-size: var(--fs-15);
    }

    .chips {
      grid-area: ch;
      gap: 4px;
    }

    .chips:empty {
      display: none;
    }

    .ec {
      height: 20px;
      padding: 0 6px;
      font-size: 11.5px;
    }

    .fl {
      grid-area: fl;
      line-height: 1.35;
    }

    .fl:empty {
      display: none;
    }

    .more {
      margin: 6px 4px 8px;
    }

    .pn {
      font-size: var(--fs-16);
    }

    .pane h3 {
      margin-top: 10px;
      font-size: var(--fs-13);
    }

    .kv {
      padding: 4px 0;
      font-size: var(--fs-13);
    }

    .none {
      font-size: var(--fs-12);
    }
  }
</style>
