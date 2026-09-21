<script lang="ts">
  import { onMount } from 'svelte';
  import {
    Deck,
    LinearInterpolator,
    OrthographicView,
    type Layer,
    type OrthographicViewState,
    type PickingInfo,
  } from '@deck.gl/core';
  import { LineLayer, ScatterplotLayer, TextLayer } from '@deck.gl/layers';
  import type { MapLayout, SectorLayout } from './layout';
  import type { MapNode } from './types';
  import { fmtMcap } from './format';

  interface Props {
    layout: MapLayout;
    nodes: MapNode[];
    matched: Set<number> | null;
    selected: number | null;
    relationHighlights: { index: number; kind: 'sector' | 'ownership' | 'news' | 'etf' }[];
    reduceMotion: boolean;
    onselect: (index: number | null) => void;
    onfps: (fps: number) => void;
  }

  let { layout, nodes, matched, selected, relationHighlights, reduceMotion, onselect, onfps }: Props = $props();

  // 라벨 글자 집합을 1회 고정한다 — `characterSet:'auto'` 는 새 음절이 나올 때마다 폰트 아틀라스를
  // 다시 굽는다(팬 중 최대 10회/초). 종목명·섹터명·라벨 접미 문자 전부를 미리 넣는다.
  const charSet: string[] = (() => {
    const set = new Set<string>(' ·0123456789().,-+&/');
    for (const nd of nodes) for (const ch of nd.name) set.add(ch);
    for (const s of layout.sectors) for (const ch of s.name) set.add(ch);
    return Array.from(set);
  })();

  const FONT = '"Pretendard", "Noto Sans KR", system-ui, sans-serif';

  // ── LOD 임계 ────────────────────────────────────────────────────────────────
  // rel = 현재 zoom − 전체보기 zoom. 화면 크기에 무관하게 "얼마나 파고들었나" 를 나타낸다.
  const STOCK_FADE_IN = 0.3; // rel: 종목 점이 보이기 시작
  const STOCK_FADE_FULL = 1.2; // rel: 종목 점 완전 불투명
  // 라벨은 물리적 크기 기준(종목 한 칸이 화면에서 몇 px 인가).
  const LABEL_NODE_PX_GATE = 22; // 종목 원 지름(px)이 이 이상일 때만 이름을 붙인다 — 검색 매치는 예외
  const LABEL_BUDGET_MAX = 220;
  const SECTOR_LABEL_PX_GATE = 34; // 섹터 지름이 이보다 작으면 라벨 생략
  const LABEL_INTERVAL_MS = 100; // 라벨 재계산 최소 간격(폰트 아틀라스 갱신 억제)

  type ViewState = {
    target: [number, number, number];
    zoom: number;
    minZoom: number;
    maxZoom: number;
  };

  interface NodeLabel {
    index: number;
    x: number;
    y: number;
    text: string;
  }

  // deck 인스턴스와 렌더 상태는 Svelte 반응성 밖에 둔다(프레임마다 반응성 추적이 돌면 안 된다).
  let container: HTMLDivElement;
  let deck: Deck<OrthographicView> | null = null;
  let raf = 0;
  let width = 1;
  let height = 1;
  let fitZoom = 0;
  let vs: ViewState = { target: [0, 0, 0], zoom: 0, minZoom: -2, maxZoom: 12 };
  let transitionOnce: { transitionDuration: number; transitionInterpolator: LinearInterpolator } | null = null;
  let layersDirty = true;
  let viewDirty = true;
  let lastLabelAt = 0;
  let lastLabelKey = '';
  let nodeLabels: NodeLabel[] = [];
  let sectorLabels: SectorLayout[] = [];
  let displayColors = new Uint8Array(0);
  let colorEpoch = 0;
  let frames = 0;
  let fpsWindowStart = 0;
  // `layout` 은 1회 계산 후 불변이고 이 컴포넌트는 layout 이 준비된 뒤에만 마운트된다.
  // 반응성 추적 밖에서 onMount 시점에 한 번만 읽는다(프레임 루프가 rune 을 건드리면 안 된다).
  let center: [number, number, number] = [0, 0, 0];

  function clamp(v: number, lo: number, hi: number): number {
    return v < lo ? lo : v > hi ? hi : v;
  }

  function smoothstep(a: number, b: number, x: number): number {
    if (b <= a) return x >= b ? 1 : 0;
    const t = clamp((x - a) / (b - a), 0, 1);
    return t * t * (3 - 2 * t);
  }

  function computeFitZoom(w: number, h: number): number {
    const bw = Math.max(layout.bounds[2] - layout.bounds[0], 1e-6);
    const bh = Math.max(layout.bounds[3] - layout.bounds[1], 1e-6);
    // 세로는 헤더(≈56px)·힌트 바 만큼 비워 상단 섹터 라벨이 헤더 밑에 깔리지 않게 한다.
    return Math.log2(Math.min(w / (bw * 1.08), Math.max(h - 120, 1) / (bh * 1.08)));
  }

  function applySize(w: number, h: number): void {
    width = Math.max(w, 1);
    height = Math.max(h, 1);
    fitZoom = computeFitZoom(width, height);
    vs = {
      ...vs,
      minZoom: fitZoom - 1.5,
      maxZoom: fitZoom + 11,
      zoom: clamp(vs.zoom, fitZoom - 1.5, fitZoom + 11),
    };
    viewDirty = true;
    layersDirty = true;
  }

  function recolor(): void {
    const base = layout.colors;
    if (displayColors.length !== base.length) displayColors = new Uint8Array(base.length);
    if (matched === null) {
      displayColors.set(base);
    } else {
      for (let i = 0; i < layout.n; i++) {
        const o = i * 4;
        displayColors[o] = base[o];
        displayColors[o + 1] = base[o + 1];
        displayColors[o + 2] = base[o + 2];
        displayColors[o + 3] = matched.has(i) ? 255 : 38;
      }
    }
    colorEpoch += 1;
  }

  // deck.gl 은 `data` 를 **참조 동일성**으로 비교한다. 프레임마다 새 객체를 넘기면 8.9k 노드 속성을
  // 매 프레임 재업로드한다 → 객체를 캐시하고 색이 실제로 바뀐 세대에만 새로 만든다.
  let binaryData: ReturnType<typeof makeBinary> | null = null;
  let binaryEpoch = -1;

  function makeBinary() {
    return {
      length: layout.n,
      attributes: {
        getPosition: { value: layout.positions, size: 2 },
        getRadius: { value: layout.radii, size: 1 },
        getFillColor: { value: displayColors, size: 4, normalized: true },
      },
    };
  }

  function nodeBinary() {
    if (binaryData === null || binaryEpoch !== colorEpoch) {
      binaryData = makeBinary();
      binaryEpoch = colorEpoch;
    }
    return binaryData;
  }

  // ── 라벨 선정(뷰포트 안 시총 상위 N) ────────────────────────────────────────
  function recomputeLabels(): void {
    const scale = Math.pow(2, vs.zoom);

    // 화면 좌표 충돌 제거(섹터·종목 라벨 공용) — 먼저 놓인 상자와 겹치면 건너뛴다.
    // 상자 = 글자폭 추정(한글 ≈ 글꼴 px × 0.95/자) + 배경 패딩. 평면 배열이라 프레임당 할당이 적다.
    const placed: number[] = []; // [x0, y0, x1, y1, ...]
    const collides = (x0: number, y0: number, x1: number, y1: number): boolean => {
      for (let p = 0; p < placed.length; p += 4) {
        if (x0 < placed[p + 2] && x1 > placed[p] && y0 < placed[p + 3] && y1 > placed[p + 1]) return true;
      }
      return false;
    };

    // 섹터 라벨: 큰 섹터부터(배열은 반지름 내림차순 배치 순서) 원 위 테두리에. 지름이 작으면 생략.
    const nextSectorLabels: SectorLayout[] = [];
    for (const s of layout.sectors) {
      if (s.r * 2 * scale < SECTOR_LABEL_PX_GATE) continue;
      const sx = (s.x - vs.target[0]) * scale;
      const sy = (s.y + s.r - vs.target[1]) * scale;
      const hw = (s.name.length + 4) * 6.4 + 7;
      const x0 = sx - hw, x1 = sx + hw, y0 = sy + 5, y1 = sy + 25;
      if (collides(x0, y0, x1, y1)) continue;
      placed.push(x0, y0, x1, y1);
      nextSectorLabels.push(s);
    }

    // 종목 라벨: 시총 순으로, **자기 원이 화면에서 충분히 클 때만**(시맨틱 줌 — 대형주부터 이름이 뜬다).
    const next: NodeLabel[] = [];
    const halfW = width / 2 / scale;
    const halfH = height / 2 / scale;
    const minX = vs.target[0] - halfW;
    const maxX = vs.target[0] + halfW;
    const minY = vs.target[1] - halfH;
    const maxY = vs.target[1] + halfH;
    const order = layout.orderByMcap;
    const pos = layout.positions;
    const minNodePx = LABEL_NODE_PX_GATE / scale; // 이 반지름(world) 미만은 라벨 후보가 아니다
    for (let k = 0; k < order.length && next.length < LABEL_BUDGET_MAX; k++) {
      const i = order[k];
      const r = layout.radii[i];
      if (r * 2 < minNodePx && (matched === null || !matched.has(i))) continue;
      if (matched !== null && !matched.has(i)) continue;
      const x = pos[i * 2];
      const y = pos[i * 2 + 1];
      if (x < minX || x > maxX || y < minY || y > maxY) continue;
      const text = nodes[i].name;
      // 라벨은 자기 원의 아래 테두리에 붙인다(원 중심이 아니라) — 큰 원이 라벨을 삼키지 않게.
      const ly = y - r;
      const sx = (x - vs.target[0]) * scale;
      const sy = (ly - vs.target[1]) * scale;
      const hw = text.length * 5.6 + 5;
      const x0 = sx - hw, x1 = sx + hw, y0 = sy - 24, y1 = sy - 6;
      if (collides(x0, y0, x1, y1)) continue;
      placed.push(x0, y0, x1, y1);
      next.push({ index: i, x, y: ly, text });
    }

    // 실제 집합이 바뀌었을 때만 교체 — 같은 배열이면 deck 이 폰트 아틀라스를 다시 만들지 않는다.
    // 인덱스 전체를 FNV-1a 로 굴려 "개수는 같은데 구성만 바뀐" 팬 이동도 잡는다(최대 220회).
    let h = 0x811c9dc5;
    for (let i = 0; i < next.length; i++) {
      h ^= next[i].index;
      h = Math.imul(h, 0x01000193);
    }
    for (let i = 0; i < nextSectorLabels.length; i++) {
      h ^= nextSectorLabels[i].count;
      h = Math.imul(h, 0x01000193);
    }
    const key = `${next.length}|${nextSectorLabels.length}|${h >>> 0}`;
    if (key !== lastLabelKey) {
      lastLabelKey = key;
      nodeLabels = next;
      sectorLabels = nextSectorLabels;
      layersDirty = true;
    }
  }

  function buildLayers() {
    const rel = vs.zoom - fitZoom;
    // 검색 중에는 전체 보기에서도 종목 점을 보인다 — "지도에서 강조" 가 거짓이 되지 않게(매치 외는 디밍).
    const stockAlpha = matched !== null ? Math.max(0.9, smoothstep(STOCK_FADE_IN, STOCK_FADE_FULL, rel))
      : smoothstep(STOCK_FADE_IN, STOCK_FADE_FULL, rel);
    const discAlpha = 1 - 0.78 * stockAlpha;

    const layers: Layer[] = [
      new ScatterplotLayer<SectorLayout>({
        id: 'sector-fill',
        data: layout.sectors,
        radiusUnits: 'common',
        getPosition: (d) => [d.x, d.y],
        getRadius: (d) => d.r,
        getFillColor: (d) => [d.rgb[0], d.rgb[1], d.rgb[2], 84],
        filled: true,
        stroked: false,
        // 깊게 파고든 뒤에는 섹터 디스크가 클릭을 먹지 않게 한다 —
        // 그 구간에서 빈 곳 클릭은 "선택 해제" 여야 한다.
        pickable: stockAlpha < 0.9,
        opacity: 0.3 + 0.7 * discAlpha,
      }),
      new ScatterplotLayer<SectorLayout>({
        id: 'sector-ring',
        data: layout.sectors,
        radiusUnits: 'common',
        getPosition: (d) => [d.x, d.y],
        getRadius: (d) => d.r,
        filled: false,
        stroked: true,
        lineWidthUnits: 'pixels',
        getLineWidth: 1.1,
        getLineColor: (d) => [d.rgb[0], d.rgb[1], d.rgb[2], 165],
        pickable: false,
        opacity: 0.35 + 0.5 * discAlpha,
      }),
      new ScatterplotLayer({
        id: 'nodes',
        data: nodeBinary(),
        radiusUnits: 'common',
        radiusMinPixels: 0.5,
        radiusMaxPixels: 300,
        filled: true,
        stroked: false,
        pickable: true,
        visible: stockAlpha > 0.012,
        opacity: stockAlpha,
        updateTriggers: { getFillColor: colorEpoch },
      }),
    ];

    if (selected !== null && selected >= 0 && selected < layout.n) {
      const si = selected;
      const relationPeers: number[] = [];
      if (nodes[si]?.sector_quality === 'HEALTHY') {
        const sectorIndex = layout.sectorOf[si];
        for (const raw of layout.orderByMcap) {
          const i = Number(raw);
          if (i === si || layout.sectorOf[i] !== sectorIndex) continue;
          relationPeers.push(i);
          if (relationPeers.length >= 8) break;
        }
      }
      if (relationPeers.length) {
        layers.push(
          new LineLayer<number>({
            id: 'relation-lines',
            data: relationPeers,
            getSourcePosition: () => [layout.positions[si * 2], layout.positions[si * 2 + 1], 0],
            getTargetPosition: (i) => [layout.positions[i * 2], layout.positions[i * 2 + 1], 0],
            getColor: [36, 125, 141, 145],
            getWidth: 1.4,
            widthUnits: 'pixels',
            pickable: false,
          }),
          new ScatterplotLayer<number>({
            id: 'relation-peers',
            data: relationPeers,
            radiusUnits: 'common',
            getPosition: (i) => [layout.positions[i * 2], layout.positions[i * 2 + 1], 0],
            getRadius: (i) => layout.radii[i] * 1.15 + layout.sectors[layout.sectorOf[i]].spacing * 0.16,
            radiusMinPixels: 6,
            filled: false,
            stroked: true,
            lineWidthUnits: 'pixels',
            getLineWidth: 1.2,
            getLineColor: [36, 125, 141, 180],
            pickable: false,
          }),
        );
      }
      const relationStyles = [
        // server-fallback sector relationship (main KR healthy sector line stays the original layer)
        { kind: 'sector' as const, color: [36, 125, 141, 175] as [number, number, number, number] },
        { kind: 'ownership' as const, color: [128, 89, 190, 190] as [number, number, number, number] },
        { kind: 'news' as const, color: [214, 126, 46, 190] as [number, number, number, number] },
        { kind: 'etf' as const, color: [64, 107, 210, 190] as [number, number, number, number] },
      ];
      for (const style of relationStyles) {
        const rows = relationHighlights.filter((row) => row.kind === style.kind && row.index !== si);
        if (!rows.length) continue;
        layers.push(
          new LineLayer<(typeof rows)[number]>({
            id: 'relation-lines-' + style.kind,
            data: rows,
            getSourcePosition: () => [layout.positions[si * 2], layout.positions[si * 2 + 1], 0],
            getTargetPosition: (row) => [layout.positions[row.index * 2], layout.positions[row.index * 2 + 1], 0],
            getColor: style.color,
            getWidth: style.kind === 'ownership' ? 1.8 : 1.4,
            widthUnits: 'pixels',
            pickable: false,
          }),
          new ScatterplotLayer<(typeof rows)[number]>({
            id: 'relation-peers-' + style.kind,
            data: rows,
            radiusUnits: 'common',
            getPosition: (row) => [layout.positions[row.index * 2], layout.positions[row.index * 2 + 1], 0],
            getRadius: (row) =>
              layout.radii[row.index] * 1.15 + layout.sectors[layout.sectorOf[row.index]].spacing * 0.16,
            radiusMinPixels: 6,
            filled: false,
            stroked: true,
            lineWidthUnits: 'pixels',
            getLineWidth: 1.25,
            getLineColor: style.color,
            pickable: false,
          }),
        );
      }

      layers.push(
        new ScatterplotLayer<number>({
          id: 'selection',
          data: [si],
          radiusUnits: 'common',
          getPosition: (i) => [layout.positions[i * 2], layout.positions[i * 2 + 1], 0],
          getRadius: (i) => layout.radii[i] * 1.3 + layout.sectors[layout.sectorOf[i]].spacing * 0.25,
          radiusMinPixels: 9,
          filled: false,
          stroked: true,
          lineWidthUnits: 'pixels',
          getLineWidth: 2,
          getLineColor: [36, 125, 141, 235],
          pickable: false,
          updateTriggers: { getPosition: si, getRadius: si },
        }),
      );
    }

    layers.push(
      new TextLayer<SectorLayout>({
        id: 'sector-labels',
        data: sectorLabels,
        getPosition: (d) => [d.x, d.y + d.r, 0],
        getText: (d) => `${d.name} · ${d.count}`,
        getSize: 13,
        sizeUnits: 'pixels',
        getColor: [32, 49, 60, 238],
        getTextAnchor: 'middle',
        getAlignmentBaseline: 'bottom',
        getPixelOffset: [0, -5],
        fontFamily: FONT,
        fontWeight: 600,
        characterSet: charSet,
        fontSettings: { fontSize: 34, buffer: 4, sdf: false },
        background: true,
        getBackgroundColor: [255, 255, 255, 222],
        backgroundPadding: [7, 3, 7, 3],
        pickable: false,
      }),
      new TextLayer<NodeLabel>({
        id: 'node-labels',
        data: nodeLabels,
        getPosition: (d) => [d.x, d.y, 0],
        getText: (d) => d.text,
        getSize: 11.5,
        sizeUnits: 'pixels',
        getColor: [35, 52, 63, 242],
        getTextAnchor: 'middle',
        getAlignmentBaseline: 'top',
        getPixelOffset: [0, 7],
        fontFamily: FONT,
        fontWeight: 500,
        characterSet: charSet,
        fontSettings: { fontSize: 30, buffer: 3, sdf: false },
        background: true,
        getBackgroundColor: [255, 255, 255, 212],
        backgroundPadding: [4, 2, 4, 2],
        pickable: false,
      }),
    );

    return layers;
  }

  function readViewState(v: OrthographicViewState): ViewState {
    const t = v.target ?? vs.target;
    const z = typeof v.zoom === 'number' ? v.zoom : Array.isArray(v.zoom) ? v.zoom[0] : vs.zoom;
    return { target: [t[0] ?? 0, t[1] ?? 0, 0], zoom: z, minZoom: vs.minZoom, maxZoom: vs.maxZoom };
  }

  function currentViewStateProp() {
    if (transitionOnce) {
      const t = transitionOnce;
      transitionOnce = null;
      return { ...vs, ...t };
    }
    return vs;
  }

  function frame(now: number): void {
    raf = requestAnimationFrame(frame);
    if (!deck) return;

    frames += 1;
    if (fpsWindowStart === 0) fpsWindowStart = now;
    else if (now - fpsWindowStart >= 500) {
      onfps((frames * 1000) / (now - fpsWindowStart));
      frames = 0;
      fpsWindowStart = now;
    }

    if (viewDirty && now - lastLabelAt >= LABEL_INTERVAL_MS) {
      viewDirty = false;
      lastLabelAt = now;
      recomputeLabels();
    }

    if (layersDirty) {
      layersDirty = false;
      deck.setProps({ viewState: currentViewStateProp(), layers: buildLayers() });
    }
  }

  function tooltip(info: PickingInfo): { text: string; style: Record<string, string> } | null {
    if (!info.layer || info.layer.id !== 'nodes' || info.index === undefined || info.index < 0) return null;
    const nd = nodes[info.index];
    if (!nd) return null;
    const sector = layout.sectors[layout.sectorOf[info.index]];
    return {
      text: `${nd.name} (${nd.symbol})\n${nd.market} · ${sector ? sector.name : '미상'}\n시총 ${fmtMcap(nd.mcap_100m)}`,
      style: {
        background: 'rgba(255,255,255,0.96)',
        border: '1px solid rgba(32,52,64,0.16)',
        borderRadius: '6px',
        color: '#16212a',
        font: '12px/1.5 "Pretendard","Noto Sans KR",system-ui,sans-serif',
        padding: '8px 10px',
        whiteSpace: 'pre',
        pointerEvents: 'none',
      },
    };
  }

  function handleClick(info: PickingInfo): void {
    if (info.layer && info.layer.id === 'nodes' && info.index !== undefined && info.index >= 0) {
      onselect(info.index);
      return;
    }
    if (info.layer && info.layer.id === 'sector-fill' && info.index !== undefined && info.index >= 0) {
      const s = layout.sectors[info.index];
      if (s) flyToSectorLayout(s);
      return;
    }
    onselect(null);
  }

  function beginTransition(duration: number): void {
    transitionOnce = reduceMotion
      ? null
      : { transitionDuration: duration, transitionInterpolator: new LinearInterpolator(['target', 'zoom']) };
    viewDirty = true;
    layersDirty = true;
  }

  function flyToSectorLayout(s: SectorLayout): void {
    const target: [number, number, number] = [s.x, s.y, 0];
    const zoom = clamp(
      Math.log2((0.8 * Math.min(width, height)) / Math.max(s.r * 2, 1e-6)),
      vs.minZoom,
      vs.maxZoom,
    );
    vs = { ...vs, target, zoom };
    beginTransition(750);
  }

  // ── 외부(부모) 에서 호출하는 조작 ───────────────────────────────────────────
  export function flyToSector(sectorId: string): void {
    const idx = layout.sectorIndexById.get(sectorId);
    if (idx === undefined) return;
    flyToSectorLayout(layout.sectors[idx]);
  }

  export function flyToNode(index: number): void {
    if (index < 0 || index >= layout.n) return;
    const target: [number, number, number] = [layout.positions[index * 2], layout.positions[index * 2 + 1], 0];
    const s = layout.sectors[layout.sectorOf[index]];
    const desired = Math.log2((0.32 * Math.min(width, height)) / Math.max(s ? s.spacing * 6 : 1, 1e-6));
    vs = { ...vs, target, zoom: clamp(Math.max(desired, fitZoom + 2.2), vs.minZoom, vs.maxZoom) };
    beginTransition(820);
  }

  export function flyToRelationNodes(indices: number[]): void {
    const valid = [...new Set(indices)].filter((i) => i >= 0 && i < layout.n);
    if (valid.length === 0) return;
    if (valid.length === 1) {
      flyToNode(valid[0]);
      return;
    }
    let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
    for (const i of valid) {
      const x = layout.positions[i * 2], y = layout.positions[i * 2 + 1];
      minX = Math.min(minX, x); maxX = Math.max(maxX, x);
      minY = Math.min(minY, y); maxY = Math.max(maxY, y);
    }
    const spanX = Math.max(maxX - minX, 1);
    const spanY = Math.max(maxY - minY, 1);
    const target: [number, number, number] = [(minX + maxX) / 2, (minY + maxY) / 2, 0];
    const usableW = width * 0.76;
    const usableH = height * 0.56;
    const zoom = clamp(
      Math.log2(Math.min(usableW / (spanX * 1.25), usableH / (spanY * 1.25))),
      vs.minZoom,
      vs.maxZoom,
    );
    vs = { ...vs, target, zoom };
    beginTransition(760);
  }

  export function resetView(): void {
    vs = { ...vs, target: center, zoom: fitZoom };
    beginTransition(700);
  }

  onMount(() => {
    displayColors = new Uint8Array(layout.colors.length);
    sectorLabels = layout.sectors;
    center = [
      (layout.bounds[0] + layout.bounds[2]) / 2,
      (layout.bounds[1] + layout.bounds[3]) / 2,
      0,
    ];
    applySize(container.clientWidth, container.clientHeight);
    vs = { ...vs, target: center, zoom: fitZoom };
    recolor();
    recomputeLabels();

    deck = new Deck<OrthographicView>({
      parent: container,
      views: new OrthographicView({ id: 'ortho', flipY: false }),
      controller: { inertia: 280, doubleClickZoom: false, scrollZoom: { speed: 0.014, smooth: true } },
      viewState: vs,
      layers: buildLayers(),
      getTooltip: tooltip,
      onClick: handleClick,
      getCursor: ({ isDragging, isHovering }) =>
        isDragging ? 'grabbing' : isHovering ? 'pointer' : 'grab',
      onViewStateChange: ({ viewState }) => {
        vs = readViewState(viewState);
        viewDirty = true;
        layersDirty = true;
      },
    });

    const ro = new ResizeObserver((entries) => {
      const box = entries[0]?.contentRect;
      if (box) applySize(box.width, box.height);
    });
    ro.observe(container);

    const onDblClick = () => resetView();
    container.addEventListener('dblclick', onDblClick);

    raf = requestAnimationFrame(frame);

    return () => {
      cancelAnimationFrame(raf);
      ro.disconnect();
      container.removeEventListener('dblclick', onDblClick);
      deck?.finalize();
      deck = null;
    };
  });

  // 검색/선택 변화만 반응성으로 받아 렌더 상태에 반영한다(프레임 루프는 건드리지 않는다).
  $effect(() => {
    void matched;
    recolor();
    viewDirty = true;
    layersDirty = true;
  });

  $effect(() => {
    void selected;
    layersDirty = true;
  });

  $effect(() => {
    void relationHighlights;
    layersDirty = true;
  });
</script>

<div
  class="map"
  bind:this={container}
  data-relation-highlights={relationHighlights.length}
  data-relation-kinds={[...new Set(relationHighlights.map((row) => row.kind))].join(',')}
></div>

<style>
  .map {
    position: absolute;
    inset: 0;
    background:
      radial-gradient(1100px 700px at 24% 18%, rgba(56, 84, 140, 0.24), transparent 62%),
      radial-gradient(900px 620px at 78% 74%, rgba(96, 60, 132, 0.18), transparent 60%),
      var(--bg);
  }
</style>
