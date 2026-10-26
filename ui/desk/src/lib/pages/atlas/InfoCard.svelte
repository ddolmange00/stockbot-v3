<script lang="ts">
  /**
   * 관계망 정보 카드(§21.2) — PC 오른쪽 · 폰 아래 시트. 선택한 종목·분야·섹터의 정보를 서버 값 그대로 보인다.
   * 종목 = 섹터 경로 · 시총·비중·52주 위치 · 상대강도(수익률 · 분야·섹터·시장 대비 · 섹터 안 자리 · 선도/후행) · 1단 판정 요약 ·
   * 연결(같은 분야 선두 · 분야 안 강한/약한 · 동일 발행사 · 대응 분야 · 걸친 섹터 · 연계) — 상세는 `relations?depth=1` 한 번.
   * 분야 = 섹터 · 상대강도 · 섹터 안 분야 자리 · 선두 · 강한/약한 · 대응 분야. 섹터 = 시장별 상대강도 · 시장 안 자리 · 분야 순서.
   * 목록 항목을 누르면 **선택만** 바뀐다(카메라 그대로) — [그림에서 보기]만 카메라를 옮긴다.
   */
  import { NO_REASON } from '../../blank';
  import { logoPath, type AtlasMarket, type RelationshipGraphData } from '../../data/atlas';
  import { requestRelations } from '../../data/client.svelte';
  import { describeError, type RelationsOutcome } from '../../data/protocol';
  import { say } from '../../glossary';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import { fieldStandouts, monogram, nodeValue, WINDOW_INDEX, type ColorBasis, type Selection, type World } from './constellation';
  import { pctText, tone } from './graph';
  import { memberText } from './runnerView';
  import { mcapText } from './view';
  import { plainWords } from '../analysis/plainWords';

  let {
    world,
    selection,
    window,
    basis,
    onselect,
    onlook,
    onopen,
    onquick,
    onclose,
  }: {
    world: World;
    selection: Selection;
    window: number;
    basis: ColorBasis;
    onselect: (sel: Selection) => void;
    onlook: (sel: Selection) => void;
    onopen: (market: AtlasMarket, code: string) => void;
    onquick: (market: AtlasMarket, code: string, el: HTMLElement) => void;
    onclose: () => void;
  } = $props();

  const WORD: Record<AtlasMarket, string> = { KR: '국장', US: '미장' };
  const wi = $derived(WINDOW_INDEX[window] ?? 0);
  const node = $derived(selection?.kind === 'node' ? (world.nodes[selection.index] ?? null) : null);
  const field = $derived(
    selection?.kind === 'field' ? (world.fields[selection.index] ?? null) : node ? (world.fields[node.field] ?? null) : null,
  );
  const block = $derived(selection?.kind === 'block' ? (world.blocks[selection.index] ?? null) : null);
  const docOf = (m: AtlasMarket) => world.docs[m];
  const unitOf = (m: AtlasMarket) => docOf(m)?.mcap_unit ?? '';

  // ── 종목 상세: relations 1단계 한 번 ──
  let rel = $state<{ key: string; outcome: RelationsOutcome | 'pending' } | null>(null);
  $effect(() => {
    const n = node;
    if (!n) {
      rel = null;
      return;
    }
    const key = `${n.market}:${n.row.code}`;
    let live = true;
    rel = { key, outcome: 'pending' };
    requestRelations({ market: n.market, code: n.row.code, depth: 1 }).then((outcome) => {
      if (live) rel = { key, outcome };
    });
    return () => {
      live = false;
    };
  });
  const detail = $derived<RelationshipGraphData | null>(rel && rel.outcome !== 'pending' && rel.outcome.kind === 'ready' ? rel.outcome.env.data : null);

  const sectorName = (id: string | null): string => {
    if (id === null) return '섹터 없음';
    for (const d of [world.docs.KR, world.docs.US]) {
      const s = d?.sectors.find((x) => x.id === id);
      if (s) return s.name;
    }
    return id;
  };
  const cell = (v: number | null, unit: '%' | '%p' = '%p') => pctText(v, unit) ?? '—';
  const bp = (v: number | null) => (v === null ? '—' : `${(v / 100).toLocaleString('ko-KR', { maximumFractionDigits: 2 })}%`);
  const nodeSel = (i: number): Selection => ({ kind: 'node', index: i });

  function counterparts(f: number): number[] {
    return world.fieldEdges.filter((e) => e.a === f || e.b === f).map((e) => (e.a === f ? e.b : e.a));
  }

  const standouts = $derived(field ? fieldStandouts(world, world.fields.indexOf(field), window, basis) : null);
  const fieldRs = $derived(field ? (docOf(field.market)?.fields[field.index]?.rs ?? []) : []);
  let logoFailed = $state(false);
  $effect(() => {
    void node;
    logoFailed = false;
  });

  /** 섹터 블록의 한 시장 분야를 섹터 대비(서버 값)로 정렬 — 앞 4 · 끝 3(표시만). */
  function blockFields(ci: number): { i: number; name: string; v: number | null }[] {
    const cl = world.clusters[ci];
    const b = world.blocks.findIndex((x) => x.clusters.includes(ci));
    const doc = docOf(cl.market);
    const rows = world.fields
      .map((f, i) => ({ i, name: f.name, f, v: doc?.fields[f.index]?.rs.find((r) => r.window === window)?.vs_sector_pct ?? null }))
      .filter((x) => x.f.block === b && x.f.market === cl.market && x.v !== null)
      .sort((a, c) => (c.v ?? 0) - (a.v ?? 0))
      .map(({ i, name, v }) => ({ i, name, v }));
    return rows.length > 7 ? [...rows.slice(0, 4), ...rows.slice(-3)] : rows;
  }

  const favorable = $derived(detail?.verdicts?.metrics.filter((m) => m.verdict === 'FAVORABLE') ?? []);
  const unfavorable = $derived(detail?.verdicts?.metrics.filter((m) => m.verdict === 'UNFAVORABLE') ?? []);
</script>

<aside class="card" aria-label="선택한 것의 정보">
  <div class="top">
    {#if node}
      <span class="badge" aria-hidden="true">
        {#if node.row.logo && !logoFailed}<img src={logoPath(node.market, node.row.code)} alt="" onerror={() => (logoFailed = true)} />{:else}<span class="mono-g">{monogram(node.market, node.row)}</span>{/if}
      </span>
      <div class="ttl">
        <p class="name"><b>{node.row.name}</b> <span class="code">{node.row.code}</span></p>
        <p class="path">{WORD[node.market]} · {sectorName(field?.sector ?? null)} › {field?.name ?? '분야 없음'}</p>
      </div>
    {:else if field}
      <div class="ttl">
        <p class="name"><b>{field.name}</b></p>
        <p class="path">{WORD[field.market]} 분야 · {sectorName(field.sector)} · {field.members.length.toLocaleString('ko-KR')}종목</p>
      </div>
    {:else if block}
      <div class="ttl">
        <p class="name"><b>{block.name}</b></p>
        <p class="path">섹터 · {block.clusters.map((c) => WORD[world.clusters[c].market]).join(' · ')}</p>
      </div>
    {/if}
    <button type="button" class="x" aria-label="선택 해제" onclick={onclose}>×</button>
  </div>

  <div class="acts">
    <button type="button" onclick={() => onlook(selection)}>그림에서 보기</button>
    {#if node}
      <button type="button" onclick={() => onopen(node.market, node.row.code)}>종목분석 열기</button>
      <button type="button" onclick={(e) => onquick(node.market, node.row.code, e.currentTarget)}>빠른 보기</button>
    {/if}
  </div>

  {#if node}
    {@const r = node.row}
    {@const m = r.marks?.[wi] ?? 0}
    <section>
      <dl class="facts">
        <div><dt>시총</dt><dd>{mcapText(r.mcap, unitOf(node.market)) ?? NO_REASON}</dd></div>
        <div><dt>분야 안 비중</dt><dd class="tnum">{bp(r.w_field_bp)}</dd></div>
        <div><dt>섹터 안 비중</dt><dd class="tnum">{bp(r.w_sector_bp)}</dd></div>
        <div><dt>52주 위치</dt><dd class="tnum" use:tip={detail?.position52?.blank_reason ?? null}>{r.w52 === null ? '—' : `${r.w52.toLocaleString('ko-KR', { maximumFractionDigits: 1 })}%`}</dd></div>
      </dl>
      {#if detail?.position52 && detail.position52.pct !== null}
        <p class="basis">52주 저 {detail.position52.low_252?.toLocaleString('ko-KR')} · 고 {detail.position52.high_252?.toLocaleString('ko-KR')} · 종가 {detail.position52.close?.toLocaleString('ko-KR')} ({detail.position52.close_date ?? '—'})</p>
      {/if}
    </section>

    <section>
      <p class="k">상대강도 {#if m !== 0}<span class="mark" class:up={m > 0} class:down={m < 0}>{m > 0 ? '섹터 안 선도' : '섹터 안 후행'} ({window}세션)</span>{/if}</p>
      {#if !detail}
        {#if rel && rel.outcome !== 'pending' && rel.outcome.kind === 'error'}
          <p class="muted">{describeError(rel.outcome.error)}</p>
        {:else}
          <SkLines lines={5} />
        {/if}
      {:else if detail.rs}
        <table class="rs">
          <thead><tr><th></th>{#each detail.rs.windows as w (w.window)}<th class:on={w.window === window}>{w.window}세션</th>{/each}</tr></thead>
          <tbody>
            <tr><th>수익률</th>{#each detail.rs.windows as w (w.window)}<td class="tnum" use:tip={w.blank_reason}>{cell(w.return_pct, '%')}</td>{/each}</tr>
            <tr><th>분야 대비</th>{#each detail.rs.windows as w (w.window)}<td class="tnum tone-{tone(w.vs_field_pct)}">{cell(w.vs_field_pct)}</td>{/each}</tr>
            <tr><th>섹터 대비</th>{#each detail.rs.windows as w (w.window)}<td class="tnum tone-{tone(w.vs_sector_pct)}">{cell(w.vs_sector_pct)}</td>{/each}</tr>
            <tr><th>시장 대비</th>{#each detail.rs.windows as w (w.window)}<td class="tnum tone-{tone(w.vs_market_pct)}">{cell(w.vs_market_pct)}</td>{/each}</tr>
            <tr>
              <th>섹터 안 자리</th>
              {#each detail.standing as s (s.window)}
                <td class="tnum" use:tip={s.blank_reason}>{s.rank !== null && s.of !== null ? `${s.rank.toLocaleString('ko-KR')} / ${s.of.toLocaleString('ko-KR')}` : '—'}{s.percentile !== null ? ` · 상위 ${Math.max(0, 100 - s.percentile)}%` : ''}</td>
              {/each}
            </tr>
            <tr><th>분야 안 자리</th>{#each detail.rs.windows as w (w.window)}<td class="tnum">{w.rank_in_field ? `${w.rank_in_field.rank} / ${w.rank_in_field.of}` : '—'}</td>{/each}</tr>
          </tbody>
        </table>
        <!-- 데스크 계산 출처 문장(서버 RS_DESK — 저장소 · 설계 절 번호가 든 개발 말)은 기준일 줄의 툴팁으로(정민님 2026-10-26: 화면에 개발 글자 금지). -->
        <p class="basis" use:tip={detail.rs.desk ?? null}>기준일 {detail.rs.as_of ?? '—'} · 시장 = {detail.rs.benchmark.name ?? detail.rs.benchmark.instrument_id ?? '—'} · 비중 기준 = 현재 시총 · 데스크 계산(러너 등급과 별개)</p>
        {#if detail.rs.runner}<p class="basis">{memberText(detail.rs.runner)}</p>{/if}
      {:else}
        <p class="muted">상대강도 없음</p>
      {/if}
    </section>

    {#if detail?.verdicts}
      <section>
        <p class="k">판정 요약 <span class="dim">(1단 분석 · 같은 섹터 비교{detail.verdicts.date ? ` · ${detail.verdicts.date}` : ''})</span></p>
        {#if detail.verdicts.metrics.length === 0}
          {@const why = plainWords(detail.verdicts.blank_reason ?? '판정 없음')}
          <p class="muted" use:tip={why.raw}>{why.text}</p>
        {:else}
          <p class="vd"><span class="lbl up">유리 {favorable.length}</span>{#each favorable as v (v.metric)}<span class="chip" use:tip={v.percentile !== null ? `섹터 ${v.sample ?? '—'}종목 중 백분위 ${Math.round(v.percentile)}` : null}>{say('metric', v.metric)}</span>{:else}<span class="dim">없음</span>{/each}</p>
          <p class="vd"><span class="lbl down">불리 {unfavorable.length}</span>{#each unfavorable as v (v.metric)}<span class="chip" use:tip={v.percentile !== null ? `섹터 ${v.sample ?? '—'}종목 중 백분위 ${Math.round(v.percentile)}` : null}>{say('metric', v.metric)}</span>{:else}<span class="dim">없음</span>{/each}</p>
        {/if}
      </section>
    {/if}
  {:else if field}
    <section>
      <table class="rs">
        <thead><tr><th></th>{#each fieldRs as w (w.window)}<th class:on={w.window === window}>{w.window}세션</th>{/each}</tr></thead>
        <tbody>
          <tr><th>수익률(시총 가중)</th>{#each fieldRs as w (w.window)}<td class="tnum" use:tip={w.blank_reason}>{cell(w.return_pct, '%')}</td>{/each}</tr>
          <tr><th>섹터 대비</th>{#each fieldRs as w (w.window)}<td class="tnum tone-{tone(w.vs_sector_pct)}">{cell(w.vs_sector_pct)}</td>{/each}</tr>
          <tr><th>시장 대비</th>{#each fieldRs as w (w.window)}<td class="tnum tone-{tone(w.vs_market_pct)}">{cell(w.vs_market_pct)}</td>{/each}</tr>
          <tr><th>섹터 안 분야 자리</th>{#each fieldRs as w (w.window)}<td class="tnum">{w.rank !== null && w.of !== null ? `${w.rank} / ${w.of}` : '—'}</td>{/each}</tr>
        </tbody>
      </table>
    </section>
  {:else if block}
    {#each block.clusters as ci (ci)}
      {@const cl = world.clusters[ci]}
      {@const s = docOf(cl.market)?.sectors.find((x) => x.id === block.sector)}
      {@const g = s?.rs.find((x) => x.window === window)}
      <section>
        <p class="k">{WORD[cl.market]} · 분야 {s?.fields ?? 0} · {(s?.count ?? 0).toLocaleString('ko-KR')}종목</p>
        <p>
          {window}세션 <span class="tnum">{cell(g?.return_pct ?? null, '%')}</span> · 시장 대비 <span class="tnum tone-{tone(g?.vs_market_pct ?? null)}">{cell(g?.vs_market_pct ?? null)}</span>
          {#if g?.rank !== null && g?.rank !== undefined && g?.of}<span class="dim"> · 시장 안 {g.rank} / {g.of}</span>{/if}
        </p>
        {#if g?.blank_reason}<p class="basis">{g.blank_reason}</p>{/if}
        <p class="rk">분야(섹터 대비 {window}세션, 강한 순 · 약한 끝)</p>
        <ul class="plain">
          {#each blockFields(ci) as x (x.i)}
            <li><button type="button" class="link" onclick={() => onselect({ kind: 'field', index: x.i })}>{x.name}</button> <span class="tnum tone-{tone(x.v)}">{cell(x.v)}</span></li>
          {:else}
            <li class="dim">값 있는 분야 없음</li>
          {/each}
        </ul>
      </section>
    {/each}
  {/if}

  {#if field && standouts && selection?.kind !== 'block'}
    {@const fi = world.fields.indexOf(field)}
    <section>
      <p class="k">연결된 종목 · {field.name}</p>
      <div class="rel">
        <p class="rk">선두(시총)</p>
        <p class="peers">
          {#each standouts.leaders as i (i)}
            {@const n = world.nodes[i]}
            <button type="button" class="peer" class:me={node === n} onclick={() => onselect(nodeSel(i))}>{n.row.name} <span class="tnum tone-{tone(nodeValue(n.row, window, basis))}">{cell(nodeValue(n.row, window, basis))}</span></button>
          {:else}<span class="dim">시총이 있는 종목 없음</span>{/each}
        </p>
        <p class="rk">{basis === 'field' ? '분야' : '섹터'} 대비 강한</p>
        <p class="peers">
          {#each standouts.strong as i (i)}
            {@const n = world.nodes[i]}
            <button type="button" class="peer" class:me={node === n} onclick={() => onselect(nodeSel(i))}>{n.row.name} <span class="tnum tone-{tone(nodeValue(n.row, window, basis))}">{cell(nodeValue(n.row, window, basis))}</span></button>
          {:else}<span class="dim">값 있는 종목 없음</span>{/each}
        </p>
        {#if standouts.weak.length}
          <p class="rk">약한</p>
          <p class="peers">
            {#each standouts.weak as i (i)}
              {@const n = world.nodes[i]}
              <button type="button" class="peer" class:me={node === n} onclick={() => onselect(nodeSel(i))}>{n.row.name} <span class="tnum tone-{tone(nodeValue(n.row, window, basis))}">{cell(nodeValue(n.row, window, basis))}</span></button>
            {/each}
          </p>
        {/if}
        {#if counterparts(fi).length}
          <p class="rk">{field.market === 'KR' ? '미장' : '국장'} 대응 분야 <span class="dim">(선언 매핑 · {say('reviewState', docOf(field.market)?.taxonomy_review ?? null)})</span></p>
          <p class="peers">
            {#each counterparts(fi) as o (o)}
              {@const of = world.fields[o]}
              {@const v = docOf(of.market)?.fields[of.index]?.rs.find((r) => r.window === window)?.vs_sector_pct ?? null}
              <button type="button" class="peer" onclick={() => onselect({ kind: 'field', index: o })}>{of.name} <span class="tnum tone-{tone(v)}">{cell(v)}</span></button>
            {/each}
          </p>
        {:else if field.market === 'KR' ? !world.docs.US : !world.docs.KR}
          <p class="basis">다른 시장 대응 분야는 [국장·미장 함께]에서 보입니다.</p>
        {/if}
        {#if node && detail?.issuers.length}
          <p class="rk">동일 발행사(다른 시장)</p>
          <p class="peers">
            {#each detail.issuers as is (is.market + is.code)}
              {@const other = world.byKey.get(`${is.market}:${is.code}`)}
              {#if other !== undefined}
                <button type="button" class="peer" onclick={() => onselect(nodeSel(other))}>{is.name ?? is.code} <span class="dim">{WORD[is.market]}</span></button>
              {:else}
                <span>{is.name ?? is.code} <span class="dim">{WORD[is.market]}</span></span>
              {/if}
              {#if is.evidence_url}<a class="src" href={is.evidence_url} target="_blank" rel="noopener noreferrer">근거</a>{/if}
            {/each}
          </p>
        {/if}
        {#if node && node.row.spans}
          <p class="rk">다른 섹터에도 걸침 <span class="dim">(섹터 ETF 편입)</span></p>
          <p class="peers">
            {#each node.row.spans as s (s)}
              {@const b = world.blockBySector.get(s)}
              <button type="button" class="peer" onclick={() => b !== undefined && onselect({ kind: 'block', index: b })}>{sectorName(s)}</button>
            {/each}
          </p>
        {/if}
        {#if node && detail}
          {#each detail.links as l (l.relation_id)}
            <p class="basis">연계 자산 → {l.other.name ?? l.other.code}{l.label ? ` · ${l.label}` : ''}{#if l.evidence_url} · <a href={l.evidence_url} target="_blank" rel="noopener noreferrer">근거</a>{/if}</p>
          {/each}
        {/if}
      </div>
    </section>
  {/if}
</aside>

<style>
  .card {
    display: grid;
    align-content: start;
    gap: 10px;
    font-size: var(--fs-14);
    min-width: 0;
    -webkit-touch-callout: none;
  }

  .top {
    display: flex;
    gap: 10px;
    align-items: center;
  }

  .badge {
    flex: none;
    width: 40px;
    height: 40px;
    border-radius: 50%;
    overflow: hidden;
    background: var(--s2);
    display: grid;
    place-items: center;
  }

  .badge img {
    width: 100%;
    height: 100%;
  }

  .mono-g {
    font-weight: 600;
    color: var(--ink2);
  }

  .ttl {
    flex: 1;
    min-width: 0;
  }

  .name {
    font-size: var(--fs-15);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .code {
    font-family: var(--f-mono);
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .path {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .x {
    flex: none;
    width: 40px;
    height: 40px;
    font-size: 20px;
    color: var(--ink3);
  }

  .acts {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .acts button {
    min-height: 36px;
    padding: 4px 12px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    color: var(--ink);
  }

  section {
    display: grid;
    gap: 5px;
    border-top: 1px solid var(--line);
    padding-top: 8px;
  }

  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .mark {
    margin-left: 6px;
    font-weight: 600;
  }

  .facts {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 4px 12px;
  }

  .facts div {
    display: flex;
    justify-content: space-between;
    gap: 6px;
    border-bottom: 1px solid var(--line);
  }

  dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  dd {
    color: var(--ink);
  }

  table {
    border-collapse: collapse;
    width: 100%;
    font-size: var(--fs-13);
  }

  th,
  td {
    text-align: right;
    padding: 2px 4px;
    border-bottom: 1px solid var(--line);
  }

  th:first-child {
    text-align: left;
    font-weight: 400;
    color: var(--ink3);
  }

  thead th {
    color: var(--ink3);
    font-weight: 400;
  }

  thead th.on {
    color: var(--ink);
    font-weight: 600;
  }

  .vd {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    align-items: baseline;
  }

  .lbl {
    font-size: var(--fs-12);
    font-weight: 600;
    margin-right: 2px;
  }

  .chip {
    font-size: var(--fs-12);
    padding: 1px 6px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    color: var(--ink2);
  }

  .rel {
    display: grid;
    gap: 3px;
  }

  .rk {
    font-size: var(--fs-12);
    color: var(--ink3);
    margin-top: 4px;
  }

  .peers {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    align-items: center;
  }

  .peer {
    min-height: 32px;
    padding: 2px 8px;
    border: 1px solid var(--line);
    border-radius: var(--r-chip);
    color: var(--ink);
    font-size: var(--fs-13);
    text-align: left;
  }

  .peer.me {
    border-color: var(--line2);
    background: var(--s3);
  }

  .src {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .plain {
    list-style: none;
    padding: 0;
    margin: 0;
    display: grid;
    gap: 2px;
  }

  .link {
    color: var(--ink);
    text-decoration: underline;
    text-decoration-color: var(--line2);
    text-underline-offset: 2px;
    padding: 0;
    min-height: 28px;
  }

  .basis {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .muted {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .dim {
    color: var(--ink3);
  }

  .tnum {
    font-variant-numeric: tabular-nums;
  }

  .up,
  .tone-up3,
  .tone-up2 {
    color: var(--up);
  }

  .down,
  .tone-down3,
  .tone-down2 {
    color: var(--down);
  }

  @media (pointer: coarse), (max-width: 760px) {
    .acts button,
    .peer {
      min-height: 40px;
    }

    .link {
      min-height: 40px;
    }
  }
</style>
