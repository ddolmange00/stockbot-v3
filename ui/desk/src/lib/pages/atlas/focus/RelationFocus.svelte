<script lang="ts">
  /**
   * 브리핑 › 시장 지도 안 **관계망**(관계 포커스 — DESK-1018 §3.2, 정민님 2026-10-18 결정 9 · TERDIEN 시안 AtlasRelation 10-19). 2026-11-03 정민님
   * "관계망 탭을 따로 두지 말고 시장지도에서 종목 눌렀을 때 바로 저 화면으로" — 탭을 지우고 시장 지도(MapTab)가 이 화면을 그 안에서 연다(시안 A 이어 붙이기).
   * 고른 종목 하나를 가운데에 두고 관계가 있는 종목만 구역별로: 공급사 왼쪽 · 고객 오른쪽 · 같은 분야 위 · 테마 아래 ·
   * 국장↔미장 짝 오른쪽 위 · 같은 발행사·연계 자산 가운데 가까이. 관계와 출처는 서버 값(`focusModel.ts`), 배치는 구역 칸(`focusLayout.ts` — 잰 무대 폭에 이름표 폭을 어림해 이름표끼리 · 구역끼리 겹치지 않게, 11-03).
   * 중심 = 주소 `?focus=`(MapTab 이 준다) — 빈 값(옛 관계망 탭 주소)이면 지도에서 고른 종목, 없으면 그 시장 시총 1위를 가운데에 두고 주소를 그 종목으로.
   * 가운데 노드는 관계 응답 전에도 지도 문서의 행으로 그린다 — 누른 원이 옮겨 앉을 자리(focus/morph.ts). 이웃이 오면 가운데에서 제자리로 퍼지고
   * (12ms 엇갈림 · 300ms 안), 관계 목록 줄은 오른쪽 12px 에서 밀려 들어온다(18ms 엇갈림 · 220ms). 모션 줄이기 = 움직임 없음.
   * 오른쪽(폰은 아래) = 관계 목록(종류 · 이름 · 20세션 · 출처). 점 올림(마우스) = 1.6배 + 그 선만 굵게 + 출처 말풍선, 목록 줄 올림도 같은 강조 ·
   * 이웃 누름 = 그 종목으로 중심 이동(지나온 길은 위 줄, 폰 = 관계 시트) · 가운데 노드 · [종목분석 →] 누름 = 종목분석 · [← 시장 지도] · Esc · 뒤로 = 지도.
   * 점 크기 = 시총 제곱근(관계 종목 안 비교), 색·글자 = 20세션 수익률(서버 rows.ret[0]) 부호.
   */
  import { untrack } from 'svelte';
  import { desk, demandTopics, requestRelations, retryTopic } from '../../../data/client.svelte';
  import type { AtlasMarket, RelationshipGraphData } from '../../../data/atlas';
  import { currentError, describeError, type AtlasTopicId } from '../../../data/protocol';
  import { analysisPath } from '../../../nav';
  import { router } from '../../../router.svelte';
  import { reducedMotion } from '../../../shell/motion';
  import { overlays } from '../../../shell/overlay.svelte';
  import Sheet from '../../../shell/Sheet.svelte';
  import FactList, { type Fact } from '../../../widgets/FactList.svelte';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import ErrorState from '../../../widgets/state/ErrorState.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
  import { atlasSelection } from '../selection.svelte';
  import { focusModel, focusPhase, ZONE_LABEL, type FocusModel, type FocusNode, type Zone } from './focusModel';
  import { layoutFocus, type FocusLayout, type Placed } from './focusLayout';
  import { bloomTiming, EASE, fx, MOTION, rowDelay } from './morph';

  /** 구역 짧은 이름(목록 첫 칸 · 무대 머리). */
  const KIND: Record<Zone, string> = { center: '중심', supplier: '공급사', customer: '고객', peer: '같은 분야', theme: '테마', near: '연계', cross: 'KR↔US 짝' };
  /** 가운데 노드 반지름 — focusLayout `radii()` 가 중심에 주는 값(관계 응답 전에도 같은 크기로 그린다). */
  const CENTER_R = 17;

  let {
    market,
    code,
    bloomAt = null,
    leaving = false,
    onback,
    onrecenter,
  }: {
    /** 관계망 시장(주소 `?focus=` 의 시장 — 지도 탭이 브리핑 시장을 이 시장에 맞춘다). */
    market: AtlasMarket;
    /** 가운데 종목(주소). null = 지도에서 고른 종목(없으면 시총 1위) — 정하면 `onrecenter` 로 주소에 적는다. */
    code: string | null;
    /** 이웃이 가운데에서 퍼지기 시작할 시각(performance.now) — 지도 탭의 열기 전환이 준다. null = 퍼짐 없이 제자리. */
    bloomAt?: number | null;
    /** 지도로 돌아가는 중 — 새 퍼짐을 시작하지 않는다. */
    leaving?: boolean;
    /** [← 시장 지도]. */
    onback: () => void;
    /** 중심 이동(이웃 · 지나온 길 · 찾기) — 지도 탭이 주소 `?focus=` 를 바꾼다. */
    onrecenter: (market: AtlasMarket, code: string) => void;
  } = $props();

  const graphTopic = $derived<AtlasTopicId>(market === 'KR' ? 'atlasGraphKr' : 'atlasGraphUs');
  $effect(() => demandTopics('atlas-focus', [graphTopic]));
  const gState = $derived(market === 'KR' ? desk.atlasGraphKr : desk.atlasGraphUs);
  const doc = $derived(gState.env?.data && gState.env.data.market === market ? gState.env.data : null);

  let rel = $state<RelationshipGraphData | null>(null);
  let error = $state<string | null>(null);
  let trail = $state<{ market: AtlasMarket; code: string; name: string }[]>([]);
  let query = $state('');
  let hover = $state<string | null>(null);

  // 빈 중심(옛 관계망 탭 주소) = 지도에서 고른 종목, 없으면 그 시장 시총 1위.
  const start = $derived.by(() => {
    if (!doc) return null;
    if (atlasSelection.market === market && atlasSelection.code && doc.rows.some((r) => r.code === atlasSelection.code)) return atlasSelection.code;
    let best: { code: string; mcap: number } | null = null;
    for (const r of doc.rows) if (r.mcap !== null && (!best || r.mcap > best.mcap)) best = { code: r.code, mcap: r.mcap };
    return best?.code ?? doc.rows[0]?.code ?? null;
  });
  const centerCode = $derived(code ?? start);
  $effect(() => {
    const s = start;
    if (code === null && s) untrack(() => onrecenter(market, s));
  });

  let seq = 0;
  $effect(() => {
    const c = centerCode;
    const m = market;
    if (!c) return;
    const mine = ++seq;
    error = null;
    void requestRelations({ market: m, code: c, depth: 1 }).then((out) => {
      if (mine !== seq) return;
      if (out.kind === 'ready') rel = out.env.data;
      else error = describeError(out.error);
    });
  });

  const model = $derived<FocusModel | null>(doc && rel && rel.code === centerCode && rel.market === market ? focusModel(doc, rel) : null);
  // 지도 문서가 실패했으면 뼈대 대신 그 오류와 다시 시도(focusPhase).
  const phase = $derived(focusPhase(doc !== null, currentError(gState), error, model !== null));
  /** 가운데 노드 — 관계 응답 전에도 지도 문서의 행으로(이름 · 20세션). 배치가 가운데 이름표 폭을 재므로 그 앞에. */
  const centerRow = $derived(doc && centerCode ? (doc.rows.find((r) => r.code === centerCode) ?? null) : null);
  const centerName = $derived(model?.center.name ?? centerRow?.name ?? centerCode ?? '');
  const centerRet = $derived(centerRow?.ret[0] ?? null);
  // 배치 = 잰 무대 폭(px)에 이름표 폭을 어림해 구역을 겹치지 않는 칸에(focusLayout.ts — 11-03 "글자도 좀 겹친다"). 폰은 점만(이름표 감춤).
  // 무대 높이 = CSS 와 같은 최소 높이(데스크 clamp(460px, 62vh, 640px) · 폰 clamp(240px, 38vh, 320px)), 내용이 더 높으면 늘린다.
  let stageW = $state(0);
  const labels = $derived(!viewport.narrow);
  const minH = $derived(viewport.narrow ? Math.min(320, Math.max(240, viewport.height * 0.38)) : Math.min(640, Math.max(460, viewport.height * 0.62)));
  const W = $derived(stageW > 0 ? stageW : 960);
  const lay = $derived<FocusLayout | null>(
    model ? layoutFocus(model, { width: W, minHeight: minH, labels, aside: asideOf, centerAside: centerRet !== null ? pct(centerRet) : null }) : null,
  );
  const placed = $derived<Placed[]>(lay?.placed ?? []);
  const H = $derived(lay?.height ?? minH);
  const around = $derived(placed.slice(1));
  const zonesShown = $derived([...new Set(around.map((p) => p.node.zone))] as Exclude<Zone, 'center'>[]);
  const hoverNode = $derived(around.find((p) => p.node.key === hover) ?? null);
  const counts = $derived.by(() => {
    const m = new Map<Zone, number>();
    for (const p of around) m.set(p.node.zone, (m.get(p.node.zone) ?? 0) + 1);
    return m;
  });
  const centerR = $derived(placed[0]?.r ?? CENTER_R);

  function recenter(p: Placed) {
    if (p.node.zone === 'center' || !centerCode) return;
    trail = [...trail, { market, code: centerCode, name: centerName }].slice(-6);
    hover = null;
    onrecenter(p.node.market, p.node.code);
  }
  function back(i: number) {
    const t = trail[i];
    trail = trail.slice(0, i);
    onrecenter(t.market, t.code);
  }
  function jump(c: string) {
    trail = [];
    query = '';
    onrecenter(market, c);
  }
  const matches = $derived(
    doc && query.trim().length > 0
      ? doc.rows.filter((r) => r.name.includes(query.trim()) || r.code.toUpperCase().startsWith(query.trim().toUpperCase())).slice(0, 8)
      : [],
  );

  /** 20세션 수익률(서버 값) — 다른 시장 종목은 이 시장 문서에 없어 null. */
  function retOf(n: FocusNode): number | null {
    return n.market === doc?.market ? (doc.rows.find((r) => r.code === n.code)?.ret[0] ?? null) : null;
  }
  const ret20 = (p: Placed): number | null => retOf(p.node);
  const tone = (v: number | null) => (v === null ? 'none' : v >= 0 ? 'up' : 'down');
  function pct(v: number | null): string {
    return v === null ? '' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(2)}%`;
  }
  /** 이름 옆 작은 글자 — 무대가 그리는 것과 같은 것(20세션 %, 없고 다른 시장이면 시장 표지). 배치가 이 폭을 잰다. */
  function asideOf(n: FocusNode): string | null {
    const v = retOf(n);
    return v !== null ? pct(v) : n.market !== market ? n.market : null;
  }
  // ─── 폰(2026-10-26 폰 문법) — 그림은 작게(점 · 선 · 가운데 이름만), 관계 한 행(이름 | 20세션, 회색 줄 = 종류 · 근거) + 누르면 아래 시트 ───
  // 시트 = 관계 · 근거 · 20세션 · 비중 + [종목분석][빠른 보기][이 종목 중심으로]. 점 · 행 누름이 곧바로 중심을 옮기지 않는다(짝 종목이면 시장까지 바뀌던 것).
  let picked = $state<Placed | null>(null);
  const MKT: Record<AtlasMarket, string> = { KR: '국장', US: '미장' };
  function relFacts(p: Placed): Fact[] {
    const v = ret20(p);
    const out: Fact[] = [
      { label: '관계', value: KIND[p.node.zone] },
      { label: '근거', value: p.node.basis || null, why: '서버가 근거 문장을 싣지 않음' },
      { label: '20세션', value: v === null ? null : pct(v), tone: v === null ? null : v >= 0 ? 'up' : 'down', why: p.node.market !== market ? `${MKT[p.node.market]} 종목 — 이 시장 지도에 값 없음` : '서버가 20세션 수익률을 싣지 않음' },
    ];
    if (p.node.strength !== null) out.push({ label: '비중', value: `${p.node.strength.toFixed(2)}%` });
    out.push({ label: '시장 · 코드', value: `${MKT[p.node.market]} ${p.node.code}` });
    return out;
  }
  /** 무대 좌표 — 배치는 무대 가운데 기준 px(가장자리 여백은 배치가 남김). 가운데에서의 거리(무대 폭 · 높이에 대한 비)는 퍼짐 전환이 쓴다. */
  const fx0 = (x: number) => x / W;
  const fy0 = (y: number) => y / H;
  const left = (x: number) => `calc(50% + ${x}px)`;
  const top = (y: number) => `calc(50% + ${y}px)`;
  /** 마우스 올림만 강조(손가락 누름은 올림이 아니다 — 폰에서 강조가 남지 않게). */
  const enter = (e: PointerEvent, key: string) => {
    if (e.pointerType === 'mouse') hover = key;
  };

  // ─── 이웃 퍼짐(시안 A ③④) — 새 이웃이 그려진 직후(칠하기 전) 가운데에서 제자리로. 채움 = 지연 동안 출발 모양을 든다, 끝나면 걷는다 ───
  let stageEl = $state<HTMLDivElement>();
  let sideEl = $state<HTMLElement>();
  let armed: { at: number } | null = null;
  // 열기 전환(지도 탭이 준 시각부터) · 중심 이동(이웃 · 지나온 길 · 찾기 · 다른 화면의 [관계망에서 보기] — 새 이웃이 오는 대로).
  $effect(() => {
    const at = bloomAt;
    if (at !== null) untrack(() => (armed = { at }));
  });
  let lastCenter: string | null = null;
  $effect(() => {
    const c = centerCode ? `${market}:${centerCode}` : null;
    untrack(() => {
      if (lastCenter !== null && c !== null && c !== lastCenter) armed = { at: performance.now() };
      lastCenter = c;
    });
  });
  $effect(() => {
    void placed;
    untrack(() => {
      const a = armed;
      if (!a || !model) return;
      armed = null;
      if (leaving || reducedMotion() || document.hidden) return;
      bloom(Math.max(0, a.at - performance.now()));
    });
  });
  /** 끝까지 앞으로 간 퍼짐은 걷는다(그때 모습 = 제 모습). 거꾸로 끝난 것(지도로 돌아가는 중)은 출발 모양을 든 채 둔다. */
  function settle(a: Animation | null): void {
    const anim = a;
    if (!anim) return;
    anim.finished.then(
      () => {
        if (anim.playbackRate > 0) anim.cancel();
      },
      () => undefined,
    );
  }
  function bloom(delay: number): void {
    const stage = stageEl;
    if (stage) {
      const W = stage.clientWidth;
      const H = stage.clientHeight;
      const nodes = [...stage.querySelectorAll<HTMLElement>('[data-fx="node"]')];
      const edges = [...stage.querySelectorAll<SVGElement>('[data-fx="edge"]')];
      const { stagger, duration } = bloomTiming(nodes.length);
      nodes.forEach((el, i) => {
        const dx = Number(el.dataset.dx) * W;
        const dy = Number(el.dataset.dy) * H;
        const t = { duration, delay: delay + i * stagger, easing: EASE.quint, fill: 'both' as const };
        settle(fx(el, [{ transform: `translate(${-dx}px, ${-dy}px) translateY(-50%) scale(${MOTION.from})`, opacity: 0 }, { transform: 'translateY(-50%)', opacity: 1 }], t));
        // 선 = 가운데(그림 원점)에서 뻗는 길이 — 노드 끝을 따라간다(선의 길이일 뿐, 튀어나오는 크기 전환이 아니다).
        if (edges[i]) settle(fx(edges[i], [{ transform: 'scale(0)', opacity: 0 }, { transform: 'scale(1)', opacity: 1 }], t));
      });
      for (const el of stage.querySelectorAll('[data-fx="head"]')) settle(fx(el, [{ opacity: 0 }, { opacity: 1 }], { duration: MOTION.chrome, delay: delay + MOTION.bloom * 0.4, easing: EASE.out, fill: 'both' }));
    }
    const rows = sideEl ? [...sideEl.querySelectorAll<HTMLElement>('[data-fx="row"]')] : [];
    rows.forEach((el, i) =>
      settle(
        fx(el, [{ transform: `translateX(${MOTION.rowShift}px)`, opacity: 0 }, { transform: 'none', opacity: 1 }], {
          duration: MOTION.row,
          delay: delay + rowDelay(i),
          easing: EASE.out,
          fill: 'both',
        }),
      ),
    );
  }
</script>

<div class="focus">
  <p class="sum" data-fx="chrome">
    <span class="lamp" aria-hidden="true"></span>
    {#if centerCode}<b>{centerName}</b>{:else}관계망{/if}
    {#if model}
      관계 <b class="m">{model.nodes.length}</b>
      {#each zonesShown as z (z)}<span class="part">{KIND[z]} <b class="m">{counts.get(z) ?? 0}</b>{#if model.cut[z]}<span class="mu"> +{model.cut[z]}</span>{/if}</span>{/each}
      {#if model.nodes.length === 0}<span class="part">서버가 준 관계 없음</span>{/if}
    {/if}
    {#if centerCode}<a class="to press" href={router.href(analysisPath(market, centerCode))}>종목분석 →</a>{/if}
  </p>

  <div class="bar" data-fx="chrome">
    <button type="button" class="back press" data-fx="back" onclick={onback}>← 시장 지도</button>
    <label class="search">
      <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><circle cx="11" cy="11" r="7"></circle><path d="M20 20l-3.5-3.5"></path></svg>
      <span class="sr">중심 종목 바꾸기</span>
      <input type="search" bind:value={query} placeholder={centerCode ? `${centerName} ${centerCode}` : '이름·코드'} />
      {#if matches.length > 0}
        <ul class="hits">
          {#each matches as r (r.code)}
            <li><button type="button" onclick={() => jump(r.code)}>{r.name} <span class="mu">{r.code}</span></button></li>
          {/each}
        </ul>
      {/if}
    </label>
    {#if trail.length > 0}
      <nav class="trail" aria-label="지나온 중심">
        {#each trail as t, i (t.code + i)}<button type="button" onclick={() => back(i)}>{t.name}</button><span class="sep">›</span>{/each}
        <b>{centerName}</b>
      </nav>
    {/if}
    <span class="legend">
      <span class="lg"><i></i>공급·고객</span>
      <span class="lg"><i class="dash"></i>같은 분야</span>
      <span class="lg"><i class="dot2"></i>테마</span>
      <span class="lg"><i class="pt"></i>KR↔US 짝</span>
    </span>
  </div>

  {#if phase.kind === 'doc-error'}
    <ErrorState error={phase.error} retryAt={gState.kind === 'error' ? gState.retryAt : null} pending={gState.kind === 'loading'} onretry={() => retryTopic(graphTopic)} />
  {:else if !doc}
    <SkLines lines={8} />
  {:else}
    <div class="body">
      <div
        class="stage"
        bind:this={stageEl}
        bind:clientWidth={stageW}
        style:height="{H}px"
        style:--name-max="{lay?.nameMax ?? 132}px"
        style:--center-max="{lay?.centerNameMax ?? 200}px"
        role="group"
        aria-label="{centerName} 관계망"
      >
        <svg viewBox="{-W / 2} {-H / 2} {W} {H}" preserveAspectRatio="none" aria-hidden="true">
          {#each around as p (p.node.key)}
            <line data-fx="edge" x1="0" y1="0" x2={p.x} y2={p.y} class="edge {p.node.zone}" class:lit={hover === p.node.key} class:dim={hover !== null && hover !== p.node.key} vector-effect="non-scaling-stroke"></line>
          {/each}
        </svg>
        {#each lay?.heads ?? [] as h (h.zone)}
          <span class="grp" data-fx="head" style:left={left(h.x)} style:top={top(h.y)}>{ZONE_LABEL[h.zone]}</span>
        {/each}
        {#each around as p (p.node.key)}
          {@const v = ret20(p)}
          <button
            type="button"
            class="node {p.node.zone}"
            class:lit={hover === p.node.key}
            data-fx="node"
            data-dx={fx0(p.x)}
            data-dy={fy0(p.y)}
            style:left={left(p.x)}
            style:top={top(p.y)}
            aria-label="{p.node.name} — {KIND[p.node.zone]} · {p.node.basis}"
            onpointerenter={(e) => enter(e, p.node.key)}
            onpointerleave={() => (hover = null)}
            onfocus={(e) => {
              // 키보드 포커스만 강조(손가락 누름의 포커스는 아니다 — 폰에서 강조가 남지 않게).
              if (e.currentTarget.matches(':focus-visible')) hover = p.node.key;
            }}
            onblur={() => (hover = null)}
            onclick={() => (viewport.narrow ? (picked = p) : recenter(p))}
            ondblclick={() => router.navigate(analysisPath(p.node.market, p.node.code))}
          >
            <span class="dot tone-{tone(v)}" style:width="{p.r * 2}px" style:height="{p.r * 2}px" style:margin-left="{-p.r}px"></span>
            <span class="lb">{p.node.name}</span>
            {#if v !== null}<span class="sb tone-{tone(v)}">{pct(v)}</span>{:else if p.node.market !== market}<span class="sb">{p.node.market}</span>{/if}
          </button>
        {/each}
        {#if centerCode}
          <!-- 가운데 노드 — 누른 원이 옮겨 앉는 자리. 누름 = 종목분석(지도에서 누름 = 관계망, 한 번 더 = 종목분석). -->
          <button type="button" class="node center" style:left="50%" style:top="50%" aria-label="{centerName} — 종목분석" onclick={() => router.navigate(analysisPath(market, centerCode))}>
            <span class="dot tone-{tone(centerRet)}" data-fx="center-dot" style:width="{centerR * 2}px" style:height="{centerR * 2}px" style:margin-left="{-centerR}px"></span>
            <span class="lb" data-fx="chrome">{centerName}</span>
            {#if centerRet !== null}<span class="sb tone-{tone(centerRet)}" data-fx="chrome">{pct(centerRet)}</span>{/if}
          </button>
        {/if}
        {#if hoverNode}
          <div class="tip" role="tooltip">
            <b>{hoverNode.node.name}</b> <span class="mu m">{hoverNode.node.market} {hoverNode.node.code}</span>
            <div>{KIND[hoverNode.node.zone]} — {hoverNode.node.basis}{#if hoverNode.node.strength !== null} · 비중 {hoverNode.node.strength.toFixed(2)}%{/if}</div>
          </div>
        {/if}
      </div>

      <section class="side" bind:this={sideEl} data-fx="chrome" aria-label="관계 목록">
        <h2>관계 <span class="mu">종류 · 20세션 · 출처</span></h2>
        {#if phase.kind === 'rel-error'}
          <p class="mu">관계를 읽지 못함 — {phase.message}</p>
        {:else if !model}
          <SkLines lines={6} />
        {:else if viewport.narrow}
          {#each around as p (p.node.key)}
            {@const v = ret20(p)}
            <div data-fx="row">
              <PhoneRow
                title={p.node.name}
                aside={p.node.market !== market ? `${MKT[p.node.market]} ${p.node.code}` : p.node.code}
                line={[KIND[p.node.zone], p.node.basis].filter(Boolean).join(' · ')}
                value={v === null ? null : pct(v)}
                valueTone={v === null ? null : v >= 0 ? 'up' : 'down'}
                note={v === null ? null : '20세션'}
                label="{p.node.name} — 관계 상세"
                onopen={() => (picked = p)}
              />
            </div>
          {/each}
        {:else}
          {#each around as p (p.node.key)}
            {@const v = ret20(p)}
            <button type="button" class="rel" class:on={hover === p.node.key} data-fx="row" onpointerenter={(e) => enter(e, p.node.key)} onpointerleave={() => (hover = null)} onclick={() => recenter(p)}>
              <span class="k">{KIND[p.node.zone]}</span>
              <span class="nm">{p.node.name}</span>
              <span class="m tone-{tone(v)}">{pct(v)}</span>
              <span class="s">{p.node.basis}</span>
            </button>
          {/each}
        {/if}
        {#if model}{#each Object.entries(model.cut) as [z, n] (z)}<p class="mu more">{KIND[z as Zone]} {n}개 더 있음(구역 상한 12)</p>{/each}{/if}
      </section>
    </div>
  {/if}
</div>

{#if viewport.narrow}
  <Sheet open={picked !== null} onclose={() => (picked = null)} label={picked?.node.name ?? '관계'}>
    {#snippet head()}<h2 class="psh">{picked?.node.name ?? ''}</h2>{/snippet}
    {#if picked}
      {@const p = picked}
      <div class="psb">
        <FactList label="{p.node.name} 관계" facts={relFacts(p)} />
        <div class="pacts">
          <button type="button" class="pri press" onclick={() => { picked = null; router.navigate(analysisPath(p.node.market, p.node.code)); }}>종목분석 →</button>
          <button type="button" class="press" onclick={(e) => { const el = e.currentTarget; picked = null; overlays.open('drawer', { type: 'symbol', market: p.node.market, code: p.node.code }, { returnFocus: el }); }}>빠른 보기</button>
          <button type="button" class="press" onclick={() => { picked = null; recenter(p); }}>이 종목 중심으로</button>
        </div>
      </div>
    {/if}
  </Sheet>
{/if}

<style>
  .focus {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .sum {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 12px;
    margin: 0;
    padding: 11px 0;
    border-bottom: 1px solid var(--line);
    font-size: 15px;
    font-weight: 500;
  }
  .sum .part {
    font-size: 14px;
    font-weight: 400;
    color: var(--ink2);
  }
  .sum b {
    font-weight: 600;
  }
  .lamp {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--pt);
  }
  .m {
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
  }
  .mu {
    color: var(--ink3);
  }
  .bar {
    display: flex;
    flex-wrap: wrap;
    gap: 10px 16px;
    align-items: center;
    padding: 12px 0 10px;
    border-bottom: 1px solid var(--line);
  }
  /* [← 시장 지도] · [종목분석 →] — 알약 단추. */
  .back,
  .to {
    display: inline-flex;
    align-items: center;
    height: 30px;
    padding: 0 12px;
    border: 1px solid var(--line2);
    border-radius: 999px;
    background: none;
    font: inherit;
    font-size: 13px;
    color: var(--ink);
    text-decoration: none;
    white-space: nowrap;
    cursor: pointer;
  }
  .to {
    margin-left: auto;
    font-size: 12.5px;
    font-weight: 500;
  }
  .back:focus-visible,
  .to:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }
  @media (hover: hover) and (pointer: fine) {
    .back:hover,
    .to:hover {
      border-color: var(--ink3);
    }
  }
  .search {
    position: relative;
    display: inline-flex;
    gap: 6px;
    align-items: center;
    height: 30px;
    padding: 0 10px;
    border: 1px solid var(--line2);
    border-radius: 6px;
    color: var(--ink3);
  }
  .search input {
    width: 180px;
    border: 0;
    background: none;
    font: inherit;
    font-size: 13px;
    color: var(--ink);
    outline: none;
  }
  .search:focus-within {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }
  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
  }
  .hits {
    position: absolute;
    top: 100%;
    left: 0;
    z-index: 3;
    margin: 4px 0 0;
    padding: 4px 0;
    list-style: none;
    background: var(--s1);
    border: 1px solid var(--line);
    border-radius: var(--r-chip, 4px);
    min-width: 220px;
    box-shadow: var(--shadow-overlay);
  }
  .hits button,
  .trail button {
    font: inherit;
    font-size: 13px;
    background: none;
    border: none;
    color: var(--ink);
    cursor: pointer;
    padding: 2px 8px;
    text-align: left;
  }
  .trail {
    display: inline-flex;
    align-items: center;
    font-size: 13px;
    color: var(--ink2);
  }
  .sep {
    color: var(--line2);
  }
  .legend {
    display: flex;
    gap: 14px;
    margin-left: auto;
    font-size: 12px;
    color: var(--ink3);
  }
  .lg {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  .lg i {
    display: block;
    width: 18px;
    border-top: 1.5px solid var(--ink3);
  }
  .lg i.dash {
    border-top-style: dashed;
  }
  .lg i.dot2 {
    border-top: 2px dotted var(--ink3);
  }
  .lg i.pt {
    border-top-color: var(--pt);
  }
  .body {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 340px;
    gap: 0 24px;
  }
  .stage {
    position: relative;
    height: clamp(460px, 62vh, 640px); /* 기본 — 그릴 때는 배치 높이(같은 최소 높이, 내용이 높으면 더 큼)를 style 로. */
    min-width: 0;
  }
  .stage svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }
  .edge {
    stroke: var(--line2);
    stroke-width: 1;
    transition:
      stroke-width var(--dur-hover, 120ms) var(--ease, ease),
      opacity var(--dur-hover, 120ms) var(--ease, ease);
  }
  .edge.peer {
    stroke-dasharray: 5 4;
  }
  .edge.theme {
    stroke-dasharray: 1.5 4;
    stroke-linecap: round;
    stroke-width: 1.5;
  }
  .edge.cross {
    stroke: var(--pt);
  }
  .edge.near {
    stroke: var(--ink3);
  }
  .edge.lit {
    stroke: var(--ink);
    stroke-width: 2.5;
  }
  .edge.cross.lit {
    stroke: var(--pt);
  }
  .edge.dim {
    opacity: 0.45;
  }
  .grp {
    position: absolute;
    font-size: 12px;
    color: var(--ink3);
    white-space: nowrap;
    pointer-events: none;
  }
  .node {
    position: absolute;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0;
    border: 0;
    background: none;
    font: inherit;
    font-size: 12.5px;
    color: var(--ink);
    white-space: nowrap;
    cursor: pointer;
    transform: translateY(-50%);
    /* 점 가운데(점은 왼쪽 끝 — margin-left −r) — 퍼짐 전환의 0.9 → 1 이 점을 원점으로. */
    transform-origin: 0 50%;
    z-index: 1;
  }
  .node.lit {
    z-index: 2;
  }
  .node:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 3px;
    border-radius: 4px;
  }
  .dot {
    flex: none;
    display: block;
    border-radius: 50%;
    background: var(--ink3);
    box-shadow: 0 0 0 1.5px var(--bg);
    transition: transform var(--dur-modal, 240ms) var(--ease, cubic-bezier(0.22, 1, 0.36, 1));
  }
  .node.lit .dot {
    transform: scale(1.6);
  }
  .node.center .dot {
    box-shadow:
      0 0 0 2px var(--bg),
      0 0 0 3.5px var(--ink);
  }
  .node.center .lb {
    font-size: 15px;
    font-weight: 700;
  }
  /* 이름 — 배치가 어림한 폭 상한(--name-max · --center-max, focusLayout)을 넘으면 말줄임(전체 이름은 말풍선 · 목록). */
  .lb {
    min-width: 0;
    max-width: var(--name-max, 132px);
    overflow: hidden;
    text-overflow: ellipsis;
    font-weight: 500;
    background: color-mix(in oklab, var(--bg) 82%, transparent);
  }
  .node.center .lb {
    max-width: var(--center-max, 200px);
  }
  .sb {
    font: 11.5px var(--f-mono);
    color: var(--ink3);
  }
  .tone-up {
    color: var(--up);
  }
  .tone-down {
    color: var(--down);
  }
  .dot.tone-up {
    background: var(--up);
  }
  .dot.tone-down {
    background: var(--down);
  }
  .dot.tone-none {
    background: var(--ink3);
  }
  .tip {
    position: absolute;
    left: 8px;
    bottom: 8px;
    max-width: 420px;
    padding: 6px 10px;
    font-size: 12px;
    background: var(--s1);
    border: 1px solid var(--line);
    border-radius: var(--r-chip, 4px);
    color: var(--ink);
    z-index: 3;
  }
  .side {
    min-width: 0;
    padding: 10px 0;
    border-left: 1px solid var(--line);
    padding-left: 16px;
    max-height: clamp(460px, 62vh, 640px);
    overflow-x: hidden;
    overflow-y: auto;
  }
  .side h2 {
    margin: 0 0 6px;
    font-size: 13px;
    font-weight: 600;
  }
  .side h2 .mu {
    font-weight: 400;
    font-size: 12px;
  }
  .rel {
    display: grid;
    grid-template-columns: 64px minmax(0, 1fr) auto;
    gap: 0 8px;
    width: 100%;
    padding: 5px 0;
    border: 0;
    border-bottom: 1px solid var(--line);
    background: none;
    font: inherit;
    font-size: 13px;
    color: var(--ink);
    text-align: left;
    cursor: pointer;
    transition: background var(--dur-hover, 120ms) var(--ease, ease);
  }
  .rel.on {
    background: var(--s2);
  }
  @media (hover: hover) and (pointer: fine) {
    .rel:hover {
      background: var(--s2);
    }
  }
  .rel .k {
    font-size: 12px;
    color: var(--ink3);
  }
  .rel .nm {
    overflow-wrap: anywhere;
  }
  .rel .s {
    grid-column: 2 / 4;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }
  .more {
    margin: 6px 0 0;
    font-size: 12px;
  }
  @media (prefers-reduced-motion: reduce) {
    .dot,
    .edge,
    .rel {
      transition: opacity 150ms;
    }
    .node.lit .dot {
      transform: none;
    }
  }
  @media (max-width: 1100px) {
    .body {
      grid-template-columns: 1fr;
    }
    .side {
      border-left: 0;
      padding-left: 0;
      max-height: none;
    }
  }
  /* 폰 관계 시트(넓은 화면에서는 그려지지 않는다). */
  .psh {
    font-size: var(--fs-h2);
    font-weight: 600;
  }
  .psb {
    padding: 0 16px 24px;
  }
  .pacts {
    display: grid;
    gap: 8px;
    margin-top: 16px;
  }
  .pacts button {
    min-height: 48px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-15);
    color: var(--ink);
  }
  .pacts .pri {
    border-color: var(--ink);
    background: var(--ink);
    color: var(--bg);
    font-weight: 600;
  }
  /* 폰(2026-10-26 폰 문법 · 2026-11-03 시안 A): 그림은 작게 — 점 · 선 · 가운데 이름만(이웃 이름은 아래 목록이 읽는다), 범례는 감춘다 ·
     관계 목록은 그림 아래(PhoneRow) · 중심 바꾸기 칸 44px · 16px(iOS 확대 방지) · 지나온 길 · [← 시장 지도] 단추 44px. */
  @media (max-width: 760px) {
    .focus {
      --fs-12: var(--fs-aux);
    }
    .stage {
      height: clamp(240px, 38vh, 320px);
    }
    .node:not(.center) .lb,
    .node:not(.center) .sb,
    .grp,
    .tip {
      display: none;
    }
    .node.center .lb {
      font-size: var(--fs-14);
    }
    .legend {
      display: none;
    }
    .back {
      height: 44px;
      font-size: var(--fs-14);
    }
    .to {
      height: 32px;
    }
    .search {
      flex: 1 1 100%;
      height: 44px;
    }
    .search input {
      flex: 1;
      width: auto;
      min-width: 0;
      font-size: 16px;
    }
    .hits button {
      min-height: 44px;
      font-size: var(--fs-14);
    }
    .trail {
      flex-wrap: wrap;
    }
    .trail button {
      min-height: 44px;
      font-size: var(--fs-14);
    }
    .side {
      padding-top: 4px;
    }
    .side h2 .mu {
      display: none;
    }
    .more {
      font-size: var(--fs-aux);
    }
  }
</style>
