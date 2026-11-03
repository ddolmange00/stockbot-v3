<script lang="ts">
  /**
   * 흐름 지도 아래 상세 — 고른 대상(없으면 지금 단계의 부모). 수익 분해 = 서버 조각 나열(시장 + 섹터 초과 + 분야 초과 + 종목 고유,
   * 합계 = 대상 자신의 서버 수익률), 지금 위치(창별 부모 대비·순위·비중·사분면), 종목이면 옛 시장 지도의 선택 종목 패널 그대로
   * (시장구분·업종·세부 업종·섹터 ETF·시총·연결·연계 자산·봇이 아는 것·[빠른 보기][관계망에서 보기][종목분석]).
   * 상대선(120세션)·지수 시계열은 §21.3 생산자 뒤 — 계약 공백.
   */
  import { NO_REASON, reasonText } from '../../../blank';
  import { requestRelations } from '../../../data/client.svelte';
  import type { AtlasMarket, MarketMapData, RelationshipGraphData, SectorGraphData } from '../../../data/atlas';
  import { describeError, type RelationsOutcome } from '../../../data/protocol';
  import { analysisPath, mapFocusPath } from '../../../nav';
  import { router } from '../../../router.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import Unsupported from '../../../widgets/state/Unsupported.svelte';
  import Term from '../../../widgets/Term.svelte';
  import { pctText } from '../graph';
  import { viewport } from '../../../shell/viewport.svelte';
  import { botLine, connected, groupLabel, mcapText } from '../view';
  import { axisWords, coordBlank, coords, coordText, decomposition, quadrantAt, quadrantWords, shareText, streakAt, type Axes, type FlowItem, type FlowPath, type LevelView } from './model';
  import SectorFundPanel from './SectorFundPanel.svelte';

  let {
    doc,
    map,
    path,
    view,
    axes,
    window,
    sel,
    onnetwork,
  }: {
    doc: SectorGraphData;
    map: MarketMapData | null;
    path: FlowPath;
    view: LevelView;
    axes: Axes;
    window: number;
    sel: FlowItem | null;
    /** [관계망에서 보기] — 시장 지도 안 관계망으로(누른 원이 가운데 노드로 옮겨 가는 전환과 함께). 없으면 주소 이동. */
    onnetwork?: (code: string) => void;
  } = $props();

  const WORD: Record<AtlasMarket, string> = { KR: '국장', US: '미장' };
  /** 수익 분해 읽는 법(넓은 화면 = 그림 아래 문단, 폰 = 머리 툴팁). */
  const WF_NOTE = (w: number) => `위 조각은 서버가 낸 값 그대로다(각 조각은 반올림 전 값끼리 뺀 차). 마지막 줄은 대상 자신의 ${w}세션 수익률(서버 값) — 화면이 더하지 않는다.`;

  /** 상대선 그림 — 서버 rel 배열을 그대로 잇는다(빈 날은 끊는다). */
  function relLine(rel: readonly (number | null)[]): { d: string; lo: number; hi: number; y100: number } | null {
    const ok = rel.filter((v): v is number => v !== null);
    if (ok.length < 2) return null;
    const lo = Math.min(100, ...ok);
    const hi = Math.max(100, ...ok);
    const span = hi - lo || 1;
    const y = (v: number) => 37 - ((v - lo) / span) * 34;
    let d = '';
    let pen = false;
    rel.forEach((v, i) => {
      if (v === null) {
        pen = false;
        return;
      }
      d += `${pen ? 'L' : 'M'}${((i / Math.max(1, rel.length - 1)) * 100).toFixed(2)} ${y(v).toFixed(2)}`;
      pen = true;
    });
    return { d, lo, hi, y100: y(100) };
  }

  /** 상세 대상 — 고른 항목 · 지금 단계의 부모. */
  const target = $derived.by(() => {
    if (sel) {
      if (sel.kind === 'SECTOR') return { sector: sel.id, field: null, row: null, item: sel };
      if (sel.kind === 'FIELD') return { sector: path.sector, field: sel.index, row: null, item: sel };
      return { sector: path.sector, field: path.field, row: sel.index, item: sel };
    }
    return { sector: path.sector, field: path.field, row: null, item: null };
  });

  const title = $derived.by(() => {
    if (target.row !== null) return doc.rows[target.row].name;
    if (target.field !== null) return doc.fields[target.field]?.name ?? '';
    if (target.sector !== null) return doc.sectors.find((s) => s.id === target.sector)?.name ?? target.sector;
    return `${WORD[doc.market]} 전체`;
  });

  const dec = $derived(decomposition(doc, target, window));
  const scale = $derived(Math.max(1, ...dec.rows.map((r) => Math.abs(r.value ?? 0)), Math.abs(dec.total.value ?? 0)) * 1.1);
  const pct = (v: number) => 50 + (v / scale) * 50;
  const tone = (v: number | null) => (v === null ? 'none' : v > 0.0049 ? 'up' : v < -0.0049 ? 'down' : 'flat');

  // 종목이면 옛 시장 지도 패널 — 시장 지도 행 + relations 1단계(봇이 아는 것).
  const row = $derived(target.row !== null ? doc.rows[target.row] : null);
  const node = $derived(row && map ? map.nodes.findIndex((n) => n.code === row.code) : -1);
  const conn = $derived(map && node >= 0 ? connected(map, node) : null);
  let detail = $state<{ key: string; outcome: RelationsOutcome | 'pending' } | null>(null);
  $effect(() => {
    const code = row?.code ?? null;
    const m = doc.market;
    if (code === null) {
      detail = null;
      return;
    }
    const key = `${m}:${code}`;
    let live = true;
    detail = { key, outcome: 'pending' };
    requestRelations({ market: m, code, depth: 1 }).then((outcome) => {
      if (live) detail = { key, outcome };
    });
    return () => {
      live = false;
    };
  });
  const rel = $derived<RelationshipGraphData | null>(detail && detail.outcome !== 'pending' && detail.outcome.kind === 'ready' ? detail.outcome.env.data : null);
  const relError = $derived(detail && detail.outcome !== 'pending' && detail.outcome.kind === 'error' ? describeError(detail.outcome.error) : null);

  const item = $derived<FlowItem | null>(target.item ?? (row ? (view.items.find((x) => x.code === row.code) ?? null) : null));
  const sectorName = (id: string) => doc.sectors.find((s) => s.id === id)?.name ?? id;
  /** 연계 자산 끝(서버 LinkEnd)의 시장 결측 사유 — connected() 가 옮기지 않는 blank_reason 을 원 링크에서 찾는다. */
  const endReason = (relationId: string, code: string): string | null => {
    const l = map?.links.find((x) => x.relation_id === relationId);
    return (l ? (l.a.code === code ? l.a : l.b).blank_reason : null) ?? null;
  };
  /** 문서 전체가 준비 안 됐을 때만 문서 사유·상태를 칸 사유로 쓴다. */
  const docReason = () => reasonText(doc.status === 'READY' ? null : doc.blank_reason, doc.status === 'READY' ? null : doc.status);
</script>

<section class="detail" aria-label="선택 상세">
  <div class="head">
    <h2>{title}</h2>
    <span class="meta">
      {#if row}
        <span class="mono">{row.code}</span> · {WORD[doc.market]} · 시총 {mcapText(row.mcap, doc.mcap_unit) ?? NO_REASON} · {doc.fields[row.field]?.name ?? '분야 없음'}
      {:else if target.field !== null}
        분야 · {doc.fields[target.field]?.count.toLocaleString('ko-KR')}종목 · 시총 합 {mcapText(doc.fields[target.field]?.mcap_sum ?? null, doc.mcap_unit) ?? NO_REASON}
      {:else if target.sector !== null}
        섹터 · 분야 {doc.sectors.find((s) => s.id === target.sector)?.fields} · {doc.sectors.find((s) => s.id === target.sector)?.count.toLocaleString('ko-KR')}종목
      {:else}
        기준 종목 {doc.benchmark?.name ?? doc.benchmark?.instrument_id ?? (doc.benchmark?.blank_reason ?? docReason())} · 기준일 {doc.as_of ?? docReason()}
      {/if}
    </span>
  </div>

  <div class="grid">
    <div class="col">
      <!-- 폰은 계산 설명 문장(서버 조각 · 반올림)을 화면에 두지 않고 머리 툴팁으로(2026-10-26 폰 문법 — 개발자 문장). -->
      <h3 use:tip={viewport.narrow ? WF_NOTE(window) : null}>수익 분해 <span>{window}세션{viewport.narrow ? '' : ' · 서버 조각'}</span></h3>
      <div class="wf">
        {#each dec.rows as r, i (r.label)}
          <div class="wrow">
            <span class="wl">{r.label}</span>
            <span class="wt">
              <span class="zero" style:left="50%"></span>
              {#if r.value !== null}
                <span class="bar tone-bg-{tone(r.value)}" style:left="{Math.min(pct(0), pct(r.value))}%" style:width="{Math.max(0.6, Math.abs(pct(r.value) - pct(0)))}%"></span>
              {/if}
            </span>
            <span class="wv tnum tone-{tone(r.value)}" use:tip={r.blank}>{pctText(r.value, i === 0 ? '%' : '%p') ?? reasonText(r.blank)}</span>
          </div>
        {/each}
        <div class="wrow total">
          <span class="wl">{dec.total.label}</span>
          <span class="wt">
            <span class="zero" style:left="50%"></span>
            {#if dec.total.value !== null}<span class="bar total-bar" style:left="{Math.min(pct(0), pct(dec.total.value))}%" style:width="{Math.max(0.6, Math.abs(pct(dec.total.value) - pct(0)))}%"></span>{/if}
          </span>
          <span class="wv tnum tone-{tone(dec.total.value)}" use:tip={dec.total.blank}>{pctText(dec.total.value) ?? reasonText(dec.total.blank)}</span>
        </div>
      </div>
      {#if !viewport.narrow}<p class="note">{WF_NOTE(window)}</p>{/if}
    </div>

    <div class="col">
      <h3>지금 위치</h3>
      {#if item}
        {@const c = coords(item, axes)}
        {@const q = quadrantAt(item, axes)}
        {@const n = streakAt(item, axes)}
        {@const words = axisWords(axes)}
        <dl class="facts">
          {#if axes.rot}<dt>시점</dt><dd class="tnum">{axes.rot.dates[Math.round(axes.rot.t)] ?? ''}</dd>{/if}
          {#if axes.fund}<dt>분기</dt><dd class="tnum">{axes.fund.quarters[Math.round(axes.fund.t)] ?? ''}</dd>{/if}
          <dt>{words.x}{axes.rot ? '(100 기준)' : axes.fund ? '' : ' 부모 대비'}</dt><dd class="tnum tone-{tone(c.x)}" use:tip={coordBlank(item, axes, 'x')}>{coordText(c.x, axes, 'x') ?? (coordBlank(item, axes, 'x') ?? NO_REASON)}</dd>
          <dt>{words.y}{axes.rot ? '(100 기준)' : axes.fund ? '' : ' 부모 대비'}</dt><dd class="tnum tone-{tone(c.y)}" use:tip={coordBlank(item, axes, 'y')}>{coordText(c.y, axes, 'y') ?? (coordBlank(item, axes, 'y') ?? NO_REASON)}</dd>
          {#each item.windows as w (w.window)}
            {#if w.rank}<dt>{w.window}세션 부모 안 순위</dt><dd class="tnum">{w.rank.rank} / {w.rank.of}</dd>{/if}
          {/each}
          <dt>부모 안 비중</dt>
          <dd>{#if item.shareBp !== null}<span class="tnum">{shareText(item.shareBp)}</span>{:else}<span class="dim">{item.shareBlank ?? NO_REASON}</span>{/if}</dd>
          <dt>사분면</dt><dd>{q ? `${quadrantWords(q, axes).name}${n !== null ? ` · ${n}거래일째` : ''}` : axes.rot ? '그 세션 서버 사분면 없음' : '두 창 값이 다 있어야 정해진다'}</dd>
          {#if item.spans.length}<dt>섹터 ETF 로 걸친 섹터</dt><dd>{item.spans.map(sectorName).join(' · ')}</dd>{/if}
        </dl>
      {/if}
      {#if axes.rot && item?.rot && item.rot.blank === null}
        {@const line = relLine(item.rot.rel)}
        {#if line}
          {@const at = Math.round(axes.rot.t)}
          <figure class="rel">
            <figcaption>{view.parent.name} 대비 상대선 <span class="tnum">{axes.rot.dates[0] ?? ''} = 100 → {item.rot.rel[at] !== null && item.rot.rel[at] !== undefined ? item.rot.rel[at]?.toFixed(2) : '값 없음'}</span></figcaption>
            <svg viewBox="0 0 100 40" preserveAspectRatio="none" aria-hidden="true">
              <line class="base" x1="0" x2="100" y1={line.y100} y2={line.y100} />
              <path d={line.d} />
              <line class="now" x1={(at / Math.max(1, item.rot.rel.length - 1)) * 100} x2={(at / Math.max(1, item.rot.rel.length - 1)) * 100} y1="0" y2="40" />
            </svg>
            {#if viewport.narrow}
              <p class="dim">오르면 {view.parent.name}보다 강했다는 뜻 · 범위 {line.lo.toFixed(1)}~{line.hi.toFixed(1)}</p>
            {:else}
              <p class="dim">서버 rel(자식 ÷ 부모, 첫날 100). 오르면 부모보다 강했다는 뜻이다 · 범위 {line.lo.toFixed(1)}~{line.hi.toFixed(1)}</p>
            {/if}
          </figure>
        {/if}
      {/if}
      {#if item && item.kind === 'SECTOR'}
        <!-- 섹터를 고르면 그 섹터의 펀드 · ETF 분기 포지셔닝(§26.5 — 축과 관계없이, 같은 응답). -->
        <SectorFundPanel market={doc.market} sectorId={item.id} />
      {/if}
    </div>

    {#if row}
      <div class="col">
        <h3>이 종목 <span class="legacy">옛 시장 지도 선택 패널</span></h3>
        {#if map && node >= 0 && conn}
          {@const n = map.nodes[node]}
          <dl class="facts">
            <dt>시장구분</dt><dd>{n.board}</dd>
            <dt>업종</dt><dd>{groupLabel(map.sectors[n.sector])}{map.sectors[n.sector].connects ? '' : ' — 잇지 않음'}</dd>
            {#if map.market === 'US'}
              <dt>세부 업종</dt><dd>{n.industry !== null ? groupLabel(map.industries[n.industry]) : (map.industries_blank_reason ?? NO_REASON)}</dd>
              <dt>섹터 ETF</dt><dd>{n.fund !== null ? `${map.funds[n.fund].code} · ${map.funds[n.fund].name ?? ''}` : '편입 없음'}</dd>
            {/if}
            <dt>시총</dt><dd class="tnum">{mcapText(n.mcap, map.mcap_unit) ?? (viewport.narrow ? '시총 값을 받지 못함' : '없음(생산자 값 없음)')}</dd>
          </dl>
          <p class="k">연결(서버 기준)</p>
          <ul class="conn">
            {#each map.link_kinds as k (k.kind)}
              <li>
                {#if k.status === 'OK'}
                  <span use:tip={k.basis}>{k.label}</span> <b class="tnum">{conn.byKind[k.kind] ?? 0}</b>
                {:else if k.status === 'UNSUPPORTED'}
                  <Unsupported market={WORD[map.market]} reason={k.blank_reason ?? k.basis} />
                {:else}
                  <span class="dim" use:tip={k.blank_reason}>{k.label} — <Term domain="linkKind" code={k.status} /></span>
                {/if}
              </li>
            {/each}
          </ul>
          {#each conn.external as x (x.relation_id)}
            <p class="ext">연계 자산 · {x.label ?? x.relation_id} → {x.market ? WORD[x.market as AtlasMarket] : `시장 — ${reasonText(endReason(x.relation_id, x.code))}`} {x.code}</p>
          {/each}
          <p class="k">봇이 아는 것</p>
          <ul class="bot">
            <li>{botLine(map, n) ?? '러너: 이 종목을 다루는 기록 없음'}</li>
            {#if detail?.outcome === 'pending'}
              <li class="dim">레이크 일봉 확인 중…</li>
            {:else if relError}
              <li class="dim">레이크·러너 상세를 못 받음 — {relError}</li>
            {:else if rel}
              <li use:tip={rel.bot.lake.blank_reason}>
                <Term domain="lakeCoverage" code={rel.bot.lake.status} />{#if rel.bot.lake.status === 'OK'}{` · ${rel.bot.lake.first_date} ~ ${rel.bot.lake.last_date} · ${rel.bot.lake.sessions}세션`}{/if}
              </li>
              <li use:tip={rel.bot.runtime.blank_reason}>러너 원천 <Term domain="runtimeSource" code={rel.bot.runtime.status} />{#if rel.bot.runtime.candidates.length} · 후보 {#each rel.bot.runtime.candidates as c, ci (c.candidate_id)}{ci ? ', ' : ''}<Term domain="candidateState" code={c.state} />{/each}{/if}</li>
            {/if}
          </ul>
        {:else}
          <p class="dim">시장 지도 원천에 이 종목 행이 없음{map ? '' : '(시장 지도 주제 받는 중)'}.</p>
        {/if}
        <div class="acts">
          <button type="button" onclick={(e) => overlays.open('drawer', { type: 'symbol', market: doc.market, code: row.code }, { returnFocus: e.currentTarget })}>빠른 보기</button>
          <a
            href={router.href(mapFocusPath(doc.market, row.code))}
            onclick={(e) => {
              if (!onnetwork) return;
              e.preventDefault();
              onnetwork(row.code);
            }}>관계망에서 보기</a
          >
          <a class="pri" href={router.href(analysisPath(doc.market, row.code))}>종목분석 →</a>
        </div>
      </div>
    {/if}
  </div>
</section>

<style>
  .detail {
    display: grid;
    gap: 14px;
    padding-top: 18px;
    border-top: 1px solid var(--line);
  }

  .head {
    display: flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 4px 12px;
  }

  h2 {
    font-size: var(--fs-20);
    font-weight: 600;
    color: var(--ink);
  }

  .meta {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(280px, 1fr));
    gap: 28px;
  }

  .col {
    display: grid;
    align-content: start;
    gap: 8px;
    min-width: 0;
  }

  h3 {
    font-size: var(--fs-14);
    font-weight: 650;
    color: var(--ink);
  }

  h3 span {
    margin-left: 6px;
    font-weight: 400;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .wf {
    display: grid;
    gap: 4px;
  }

  .wrow {
    display: grid;
    grid-template-columns: minmax(90px, 1.2fr) minmax(0, 2fr) 72px;
    align-items: center;
    gap: 10px;
    min-height: 28px;
  }

  .wrow.total {
    margin-top: 4px;
    padding-top: 4px;
    border-top: 1px solid var(--line);
  }

  .wl {
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .total .wl {
    color: var(--ink);
    font-weight: 600;
  }

  .wt {
    position: relative;
    height: 22px;
  }

  .zero {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 1px;
    background: var(--line2);
  }

  .bar {
    position: absolute;
    top: 5px;
    height: 12px;
    border-radius: var(--r-chip);
    transition:
      left 360ms var(--ease),
      width 360ms var(--ease);
  }

  .tone-bg-up {
    background: var(--up);
  }

  .tone-bg-down {
    background: var(--down);
  }

  .tone-bg-flat,
  .tone-bg-none {
    background: var(--ink3);
  }

  .total-bar {
    background: var(--ink);
  }

  .wv {
    text-align: right;
    font-family: var(--f-mono);
    font-size: var(--fs-13);
  }

  .note {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .rel {
    display: grid;
    gap: 4px;
    margin-top: 10px;
  }

  .rel figcaption {
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .rel svg {
    width: 100%;
    height: 56px;
  }

  .rel path {
    fill: none;
    stroke: var(--ink);
    stroke-width: 1.4;
    vector-effect: non-scaling-stroke;
  }

  .rel .base {
    stroke: var(--line2);
    stroke-dasharray: 2 3;
    vector-effect: non-scaling-stroke;
  }

  .rel .now {
    stroke: var(--pt);
    stroke-width: 1;
    vector-effect: non-scaling-stroke;
  }

  .facts {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 4px 14px;
    font-size: var(--fs-13);
  }

  .facts dt {
    color: var(--ink3);
  }

  .facts dd {
    color: var(--ink);
    text-align: right;
    overflow-wrap: anywhere;
  }

  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .conn,
  .bot {
    display: grid;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-13);
  }

  .ext {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .acts {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 4px;
  }

  .acts button,
  .acts a {
    padding: 4px 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .acts .pri {
    background: var(--ink);
    color: var(--bg);
    border-color: var(--ink);
  }

  .tone-up {
    color: var(--up);
  }

  .tone-down {
    color: var(--down);
  }

  .tone-none,
  .tone-flat,
  .dim {
    color: var(--ink3);
  }

  .mono {
    font-family: var(--f-mono);
  }

  /* 폰 — 보조 글자 13px 이상 · [빠른 보기][관계망에서 보기][종목분석] 누름 높이 44px. */
  @media (max-width: 760px) {
    .detail {
      --fs-12: var(--fs-aux);
    }

    h3 {
      font-size: var(--fs-h2);
    }

    /* 옛 화면 이름(개발 내력)은 폰 머리에 두지 않는다. */
    h3 .legacy {
      display: none;
    }

    .acts button,
    .acts a {
      display: inline-flex;
      align-items: center;
      min-height: 44px;
      padding: 0 14px;
      font-size: var(--fs-14);
    }
  }
</style>
