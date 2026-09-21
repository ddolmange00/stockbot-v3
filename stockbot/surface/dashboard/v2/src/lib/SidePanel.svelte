<script lang="ts">
  import { animate } from 'motion';
  import { fetchSymbolPresentations, type SymbolPresentation } from './api';
  import type { MapLayout } from './layout';
  import type { BadgeState, MapNode, MarketMapAsof } from './types';
  import { fmtAsof, fmtInt, fmtMcap, MISSING_LABEL } from './format';

  interface Props {
    layout: MapLayout;
    nodes: MapNode[];
    node: MapNode | null;
    nodeIndex: number | null;
    badges: BadgeState;
    asof: MarketMapAsof;
    reduceMotion: boolean;
    onclose: () => void;
    onzoom: () => void;
    onrelations: () => void;
    onselect: (index: number) => void;
  }

  let { layout, nodes, node, nodeIndex, badges, asof, reduceMotion, onclose, onzoom, onrelations, onselect }: Props = $props();

  type RelationPeer = {
    symbol: string;
    name?: string;
    market?: string;
    shared_reporters?: string[];
    shared_count?: number;
    articles?: { title?: string; url?: string }[];
    weight_pct?: number | null;
  };
  type RelationPayload = {
    sector?: { status?: string; label?: string | null; source?: string | null; peers?: RelationPeer[]; blank_reason?: string | null };
    ownership?: { status?: string; source?: string; peers?: RelationPeer[]; blank_reason?: string | null };
    news?: { status?: string; source?: string; peers?: RelationPeer[]; blank_reason?: string | null };
    etf?: {
      status?: string; source?: string; decision_weight?: number;
      memberships?: { fund_ticker?: string; fund_name?: string; peers?: RelationPeer[] }[];
      blank_reason?: string | null;
    };
    linked_ideas?: { status?: string; count?: number; blank_reason?: string | null };
    authority?: string;
  };
  type RelationState =
    | { status: 'idle' }
    | { status: 'loading' }
    | { status: 'ok'; data: RelationPayload }
    | { status: 'error'; reason: string };

  let el: HTMLElement | undefined = $state();
  let relation = $state<RelationState>({ status: 'idle' });
  let relationRequest = 0;
  let relationMapMode = $state(false);
  let presentations = $state.raw<Record<string, SymbolPresentation>>({});
  let presentationRequest = 0;

  function presentationOf(symbol: string): SymbolPresentation | undefined {
    return presentations[symbol.toUpperCase()];
  }
  function selectedSectorLabel(): string {
    if (!node || nodeIndex === null || node.sector_quality !== 'HEALTHY') return '';
    return layout.sectors[layout.sectorOf[nodeIndex]]?.name || '';
  }
  function iconUrl(meta: SymbolPresentation | undefined): string {
    return meta?.logo_url || meta?.favicon_url || meta?.favicon_fallback_url || '';
  }
  function fallbackIconUrl(meta: SymbolPresentation | undefined): string {
    const primary = iconUrl(meta);
    for (const candidate of [meta?.favicon_url, meta?.favicon_fallback_url]) {
      if (candidate && candidate !== primary) return candidate;
    }
    return '';
  }
  function monogram(meta: SymbolPresentation | undefined, fallback: string, symbol: string): string {
    return meta?.monogram || fallback.trim().slice(0, 1).toUpperCase() || symbol.slice(0, 2).toUpperCase();
  }
  function hideBrokenImage(event: Event): void {
    const image = event.currentTarget as HTMLImageElement | null;
    if (!image) return;
    const fallback = image.dataset.fallbackSrc || '';
    if (fallback && image.src !== fallback) {
      image.dataset.fallbackSrc = '';
      image.src = fallback;
      return;
    }
    // glyph stays underneath; remove dead network node entirely.
    image.remove();
  }
  function presentationSymbols(): string[] {
    if (!node) return [];
    const out = new Set<string>([node.symbol.toUpperCase()]);
    for (const i of peerIndices) out.add(nodes[i].symbol.toUpperCase());
    if (relation.status === 'ok') {
      for (const peer of relation.data.sector?.peers ?? []) out.add(peer.symbol.toUpperCase());
      for (const peer of relation.data.ownership?.peers ?? []) out.add(peer.symbol.toUpperCase());
      for (const peer of relation.data.news?.peers ?? []) out.add(peer.symbol.toUpperCase());
      for (const row of relationEtfPeers()) out.add(row.peer.symbol.toUpperCase());
    }
    return [...out].slice(0, 100);
  }

  function nodeIndexFor(symbol: string): number {
    const target = symbol.toUpperCase();
    return nodes.findIndex((row) => row.symbol.toUpperCase() === target);
  }
  function selectRelationPeer(symbol: string): void {
    const index = nodeIndexFor(symbol);
    if (index >= 0) onselect(index);
  }
  function relationEtfPeers(): { peer: RelationPeer; funds: string[] }[] {
    if (relation.status !== 'ok') return [];
    const out = new Map<string, { peer: RelationPeer; funds: string[] }>();
    for (const membership of relation.data.etf?.memberships ?? []) {
      for (const peer of membership.peers ?? []) {
        const key = peer.symbol.toUpperCase();
        const current = out.get(key) ?? { peer, funds: [] };
        current.funds.push(membership.fund_ticker || 'ETF');
        out.set(key, current);
      }
    }
    return [...out.values()].slice(0, 6);
  }

  const open = $derived(node !== null);
  const sector = $derived(
    nodeIndex === null ? null : (layout.sectors[layout.sectorOf[nodeIndex]] ?? null),
  );
  const peerIndices = $derived.by(() => {
    if (!node || nodeIndex === null || node.sector_quality !== 'HEALTHY') return [] as number[];
    const sectorIndex = layout.sectorOf[nodeIndex];
    const out: number[] = [];
    for (const raw of layout.orderByMcap) {
      const i = Number(raw);
      if (i === nodeIndex) continue;
      if (layout.sectorOf[i] !== sectorIndex) continue;
      out.push(i);
      if (out.length >= 8) break;
    }
    return out;
  });
  const badgeList = $derived.by(() => {
    if (!node) return [] as { key: string; label: string }[];
    if (badges.status !== 'ok') return [];
    const sym = node.symbol.toUpperCase();
    const out: { key: string; label: string }[] = [];
    if (badges.sets.candidates.has(sym)) out.push({ key: 'cand', label: '후보' });
    if (badges.sets.watchlist.has(sym)) out.push({ key: 'watch', label: '워치' });
    if (badges.sets.positions.has(sym)) out.push({ key: 'pos', label: '보유' });
    return out;
  });

  $effect(() => {
    const current = node;
    relationMapMode = false;
    if (!current) {
      relation = { status: 'idle' };
      return;
    }
    const request = ++relationRequest;
    relation = { status: 'loading' };
    const url =
      '/api/stock/relations?symbol=' +
      encodeURIComponent(current.symbol) +
      '&market=' +
      encodeURIComponent(current.analysis_market);
    fetch(url, { headers: { accept: 'application/json' }, cache: 'no-store' })
      .then((res) => {
        if (!res.ok) throw new Error('HTTP ' + res.status);
        return res.json() as Promise<RelationPayload & { ok?: boolean }>;
      })
      .then((data) => {
        if (request !== relationRequest) return;
        if ((data as { ok?: boolean }).ok === false) throw new Error('relation payload rejected');
        relation = { status: 'ok', data };
      })
      .catch((err) => {
        if (request !== relationRequest) return;
        relation = { status: 'error', reason: err instanceof Error ? err.message : String(err) };
      });
    return () => {
      if (request === relationRequest) relationRequest += 1;
    };
  });

  $effect(() => {
    const symbols = presentationSymbols();
    const request = ++presentationRequest;
    if (symbols.length === 0) {
      presentations = {};
      return;
    }
    fetchSymbolPresentations(symbols)
      .then((rows) => {
        if (request === presentationRequest) presentations = rows;
      })
      .catch(() => {
        if (request === presentationRequest) presentations = {};
      });
  });

  $effect(() => {
    const node_ = el;
    if (!node_) return;
    const mobile = window.matchMedia('(max-width: 760px)').matches;
    const x = mobile ? 0 : open ? 0 : 400;
    const y = mobile ? (open ? 0 : Math.max(640, window.innerHeight)) : 0;
    if (reduceMotion) {
      node_.style.transform = `translate(${x}px, ${y}px)`;
      node_.style.opacity = open ? '1' : '0';
      return;
    }
    const controls = animate(
      node_,
      { x, y, opacity: open ? 1 : 0 },
      { type: 'spring', stiffness: 300, damping: 30 },
    );
    return () => controls.stop();
  });
</script>

<aside
  class="panel glass"
  class:open
  class:relationmap={relationMapMode}
  bind:this={el}
  aria-hidden={!open}
  aria-label="선택 종목 상세"
>
  {#if node}
    {@const selfMeta = presentationOf(node.symbol)}
    <div class="head">
      <div class="stock-icon" aria-hidden="true">
        <span>{monogram(selfMeta, node.name, node.symbol)}</span>
        {#if iconUrl(selfMeta)}
          <img src={iconUrl(selfMeta)} data-fallback-src={fallbackIconUrl(selfMeta)} alt="" loading="lazy" referrerpolicy="no-referrer" onerror={hideBrokenImage} />
        {/if}
      </div>
      <div class="title">
        <h2>{selfMeta?.display_name || node.name}</h2>
        <span class="sym">
          {node.symbol} · {selfMeta?.exchange || node.market}
          {#if selfMeta?.sector || selectedSectorLabel()} · {selfMeta?.sector || selectedSectorLabel()}{/if}
        </span>
      </div>
      <button type="button" class="x" onclick={onclose} aria-label="닫기">✕</button>
    </div>

    <div class="badges">
      {#if badges.status === 'ok'}
        {#if badgeList.length === 0}
          <span class="badge none">운영 표면 등록 없음</span>
        {:else}
          {#each badgeList as b (b.key)}
            <span class="badge {b.key}">{b.label}</span>
          {/each}
        {/if}
      {:else if badges.status === 'loading'}
        <span class="badge none">상태 조회 중…</span>
      {:else}
        <span class="badge err" title={badges.reason}>상태 미확인</span>
      {/if}
    </div>

    <dl class="fields">
      <div><dt>시장</dt><dd>{node.market} <span class="dim">({node.analysis_market})</span></dd></div>
      <div>
        <dt>섹터</dt>
        <dd>
          {#if sector && node.sector_quality === 'HEALTHY'}
            <span class="swatch" style:background="rgb({sector.rgb.join(' ')})"></span>
            {sector.name}
            <span class="dim">{sector.id}</span>
          {:else if relation.status === 'ok' && relation.data.sector?.label}
            {relation.data.sector.label}
            <span class="dim">{relation.data.sector.source || 'relations'}</span>
          {:else}
            {MISSING_LABEL}
          {/if}
        </dd>
      </div>
      <div>
        <dt>시가총액</dt>
        <dd class:missing={node.mcap_quality === 'MISSING'}>{fmtMcap(node.mcap_100m)}</dd>
      </div>
      <div>
        <dt>데이터 품질</dt>
        <dd>
          <span class="q {node.sector_quality.toLowerCase()}">지도 섹터 {node.sector_quality}</span>
          <span class="q {node.mcap_quality.toLowerCase()}">지도 시총 {node.mcap_quality}</span>
        </dd>
      </div>
      {#if sector && node.sector_quality === 'HEALTHY'}
        <div>
          <dt>섹터 규모</dt>
          <dd>
            종목 {fmtInt(sector.count)} · 합산 시총 {fmtMcap(sector.mcap100m)}
            {#if sector.mcapKnown < sector.count}
              <span class="dim">(시총 수집 {fmtInt(sector.mcapKnown)}/{fmtInt(sector.count)})</span>
            {/if}
          </dd>
        </div>
      {/if}
    </dl>

    {#if peerIndices.length > 0}
      <section class="relations" aria-label="같은 섹터 관련 종목">
        <div class="rel-head">
          <strong>같은 섹터</strong>
          <span>{peerIndices.length}개 대표 종목</span>
        </div>
        <div class="peer-list">
          {#each peerIndices as i (nodes[i].id)}
            {@const peerMeta = presentationOf(nodes[i].symbol)}
            <button type="button" class="peer" onclick={() => onselect(i)}>
              <span class="peer-id">
                <span class="mini-icon" aria-hidden="true">
                  <span>{monogram(peerMeta, nodes[i].name, nodes[i].symbol)}</span>
                  {#if iconUrl(peerMeta)}
                    <img src={iconUrl(peerMeta)} data-fallback-src={fallbackIconUrl(peerMeta)} alt="" loading="lazy" referrerpolicy="no-referrer" onerror={hideBrokenImage} />
                  {/if}
                </span>
                <span class="peer-copy">
                  <span>{peerMeta?.display_name || nodes[i].name}</span>
                  <small>{nodes[i].symbol} · {fmtMcap(nodes[i].mcap_100m)}</small>
                </span>
              </span>
            </button>
          {/each}
        </div>
      </section>
    {:else if node.sector_quality !== 'HEALTHY' &&
                  !(relation.status === 'ok' && (relation.data.sector?.peers?.length ?? 0) > 0)}
      <div class="rel-note">
        지도 기본 분류에는 검증된 섹터 관계가 없습니다. 관계 원장의 실제 sector 축을 별도로 확인합니다.
      </div>
    {/if}

    {#if relation.status === 'loading'}
      <div class="rel-note">관계 근거 조회 중…</div>
    {:else if relation.status === 'error'}
      <div class="rel-note">관계 근거를 읽지 못했습니다 · {relation.reason}</div>
    {:else if relation.status === 'ok'}
      {#if node.sector_quality !== 'HEALTHY' && (relation.data.sector?.peers?.length ?? 0) > 0}
        <section class="relations live" aria-label="검증된 섹터 관련 종목">
          <div class="rel-head">
            <strong>{relation.data.sector?.label || '같은 섹터'}</strong>
            <span>{relation.data.sector?.source || 'relations'}</span>
          </div>
          <div class="peer-list">
            {#each (relation.data.sector?.peers ?? []).slice(0, 6) as peer (peer.symbol)}
              {@const peerMeta = presentationOf(peer.symbol)}
              <button type="button" class="peer" onclick={() => selectRelationPeer(peer.symbol)}>
                <span class="peer-id">
                  <span class="mini-icon" aria-hidden="true">
                    <span>{monogram(peerMeta, peer.name || peer.symbol, peer.symbol)}</span>
                    {#if iconUrl(peerMeta)}
                      <img src={iconUrl(peerMeta)} data-fallback-src={fallbackIconUrl(peerMeta)} alt="" loading="lazy" referrerpolicy="no-referrer" onerror={hideBrokenImage} />
                    {/if}
                  </span>
                  <span class="peer-copy">
                    <span>{peerMeta?.display_name || peer.name || peer.symbol}</span>
                    <small>{peer.symbol} · 실제 sector peer</small>
                  </span>
                </span>
              </button>
            {/each}
          </div>
        </section>
      {/if}

      {#if (relation.data.ownership?.peers?.length ?? 0) > 0}
        <section class="relations live" aria-label="소유 공시 연결 종목">
          <div class="rel-head"><strong>소유·공시 연결</strong><span>공통 reporter</span></div>
          <div class="peer-list">
            {#each (relation.data.ownership?.peers ?? []).slice(0, 6) as peer (peer.symbol)}
              {@const peerMeta = presentationOf(peer.symbol)}
              <button type="button" class="peer" onclick={() => selectRelationPeer(peer.symbol)}>
                <span class="peer-id">
                  <span class="mini-icon" aria-hidden="true">
                    <span>{monogram(peerMeta, peer.name || peer.symbol, peer.symbol)}</span>
                    {#if iconUrl(peerMeta)}
                      <img src={iconUrl(peerMeta)} data-fallback-src={fallbackIconUrl(peerMeta)} alt="" loading="lazy" referrerpolicy="no-referrer" onerror={hideBrokenImage} />
                    {/if}
                  </span>
                  <span class="peer-copy">
                    <span>{peerMeta?.display_name || peer.name || peer.symbol}</span>
                    <small>{peer.symbol} · {(peer.shared_reporters ?? []).slice(0, 2).join(' / ')}</small>
                  </span>
                </span>
              </button>
            {/each}
          </div>
        </section>
      {/if}

      {#if (relation.data.news?.peers?.length ?? 0) > 0}
        <section class="relations live" aria-label="같은 기사 연결 종목">
          <div class="rel-head"><strong>같은 기사에 함께 등장</strong><span>동일 URL · 인과 아님</span></div>
          <div class="peer-list">
            {#each (relation.data.news?.peers ?? []).slice(0, 6) as peer (peer.symbol)}
              {@const peerMeta = presentationOf(peer.symbol)}
              <button type="button" class="peer" onclick={() => selectRelationPeer(peer.symbol)}>
                <span class="peer-id">
                  <span class="mini-icon" aria-hidden="true">
                    <span>{monogram(peerMeta, peer.name || peer.symbol, peer.symbol)}</span>
                    {#if iconUrl(peerMeta)}
                      <img src={iconUrl(peerMeta)} data-fallback-src={fallbackIconUrl(peerMeta)} alt="" loading="lazy" referrerpolicy="no-referrer" onerror={hideBrokenImage} />
                    {/if}
                  </span>
                  <span class="peer-copy">
                    <span>{peerMeta?.display_name || peer.name || peer.symbol}</span>
                    <small>{peer.symbol} · {peer.articles?.[0]?.title || '동일 기사'}</small>
                  </span>
                </span>
              </button>
            {/each}
          </div>
        </section>
      {/if}

      {#if relationEtfPeers().length > 0}
        <section class="relations live" aria-label="섹터 ETF 동시보유 종목">
          <div class="rel-head"><strong>섹터 ETF 동시보유</strong><span>관측축 · weight 0</span></div>
          <div class="peer-list">
            {#each relationEtfPeers() as row (row.peer.symbol)}
              {@const peerMeta = presentationOf(row.peer.symbol)}
              <button type="button" class="peer" onclick={() => selectRelationPeer(row.peer.symbol)}>
                <span class="peer-id">
                  <span class="mini-icon" aria-hidden="true">
                    <span>{monogram(peerMeta, row.peer.name || row.peer.symbol, row.peer.symbol)}</span>
                    {#if iconUrl(peerMeta)}
                      <img src={iconUrl(peerMeta)} data-fallback-src={fallbackIconUrl(peerMeta)} alt="" loading="lazy" referrerpolicy="no-referrer" onerror={hideBrokenImage} />
                    {/if}
                  </span>
                  <span class="peer-copy">
                    <span>{peerMeta?.display_name || row.peer.name || row.peer.symbol}</span>
                    <small>{row.peer.symbol} · {row.funds.join(' / ')}</small>
                  </span>
                </span>
              </button>
            {/each}
          </div>
        </section>
      {/if}

      {#if !(relation.data.sector?.peers?.length ?? 0) &&
            !(relation.data.ownership?.peers?.length ?? 0) &&
            !(relation.data.news?.peers?.length ?? 0) &&
            relationEtfPeers().length === 0}
        <div class="rel-note">{relation.data.linked_ideas?.blank_reason || '검증된 추가 관계가 없습니다.'}</div>
      {/if}
    {/if}

    <div class="relation-legend" aria-label="관계선 범례">
      <span><i class="sector"></i>같은 섹터</span>
      <span><i class="ownership"></i>소유·공시</span>
      <span><i class="news"></i>동일 기사</span>
      <span><i class="etf"></i>ETF 동시보유</span>
    </div>

    <div class="actions">
      <button
        type="button"
        class="relations-action"
        onclick={() => {
          relationMapMode = !relationMapMode;
          if (relationMapMode) onrelations();
          else onzoom();
        }}
      >{relationMapMode ? '종목 중심으로 돌아가기' : '관계 지도 펼치기'}</button>
      <button type="button" onclick={onzoom}>이 종목으로 확대</button>
      <a
        class="analyze"
        href={'/v108?symbol=' + encodeURIComponent(node.symbol) + '&market=' + encodeURIComponent(node.analysis_market)}
      >종목 분석</a>
    </div>

    <p class="asof">
      as-of · KR 분류 {fmtAsof(asof.kr_sector)} · KR 시총 {fmtAsof(asof.kr_value)} · US 유니버스
      {fmtAsof(asof.us_universe)}
    </p>
    {#if node.analysis_market === 'US'}
      <p class="note">
        기본 market_map에는 US 섹터·시총이 아직 MISSING입니다. 위 관계 섹터는 US Screen/저장 분석 identity에서
        검증된 라벨만 보강하며, 지도 원 크기는 US 시총 원장이 붙기 전까지 고정 소형입니다.
      </p>
    {/if}
  {/if}
</aside>

<style>
  .panel {
    position: absolute;
    top: 12px;
    right: 12px;
    bottom: 12px;
    width: 360px;
    max-width: calc(100vw - 24px);
    z-index: 32;
    border-radius: 16px;
    padding: 16px 18px;
    overflow-y: auto;
    transform: translateX(400px);
    opacity: 0;
    pointer-events: none;
  }
  .panel.open {
    pointer-events: auto;
  }

  .head {
    display: flex;
    align-items: flex-start;
    gap: 12px;
  }
  .title {
    min-width: 0;
  }
  h2 {
    margin: 0;
    font-size: 19px;
    font-weight: 620;
    letter-spacing: -0.015em;
    color: var(--text-0);
    line-height: 1.25;
    overflow-wrap: anywhere;
  }
  .sym {
    font-size: 12px;
    color: var(--text-3);
    font-variant-numeric: tabular-nums;
  }
  .x {
    margin-left: auto;
    flex: 0 0 auto;
    font: inherit;
    font-size: 12px;
    color: var(--text-2);
    background: rgba(255, 255, 255, 0.05);
    border: 1px solid var(--line-1);
    border-radius: 8px;
    width: 26px;
    height: 26px;
    cursor: pointer;
  }
  .x:hover {
    background: rgba(255, 255, 255, 0.11);
  }

  .badges {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 12px 0 4px;
  }
  .badge {
    font-size: 11px;
    padding: 3px 9px;
    border-radius: 999px;
    border: 1px solid var(--line-1);
    color: var(--text-2);
    background: rgba(255, 255, 255, 0.04);
  }
  .badge.cand {
    color: var(--accent);
    border-color: color-mix(in srgb, var(--accent) 45%, transparent);
    background: color-mix(in srgb, var(--accent) 14%, transparent);
  }
  .badge.watch {
    color: var(--amber);
    border-color: color-mix(in srgb, var(--amber) 45%, transparent);
    background: color-mix(in srgb, var(--amber) 13%, transparent);
  }
  .badge.pos {
    color: var(--green);
    border-color: color-mix(in srgb, var(--green) 45%, transparent);
    background: color-mix(in srgb, var(--green) 13%, transparent);
  }
  .badge.err {
    color: var(--red);
    border-color: color-mix(in srgb, var(--red) 45%, transparent);
  }

  .fields {
    margin: 14px 0 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }
  .fields > div {
    display: grid;
    grid-template-columns: 82px 1fr;
    gap: 10px;
    padding: 8px 0;
    border-top: 1px solid var(--line-0);
    align-items: baseline;
  }
  dt {
    font-size: 11.5px;
    color: var(--text-3);
  }
  dd {
    margin: 0;
    font-size: 13px;
    color: var(--text-0);
    overflow-wrap: anywhere;
  }
  dd.missing {
    color: var(--text-3);
    font-style: italic;
  }
  .dim {
    color: var(--text-3);
    font-size: 11px;
  }
  .swatch {
    display: inline-block;
    width: 9px;
    height: 9px;
    border-radius: 2px;
    vertical-align: baseline;
  }
  .q {
    display: inline-block;
    font-size: 10.5px;
    padding: 2px 7px;
    border-radius: 6px;
    margin-right: 5px;
    font-variant-numeric: tabular-nums;
  }
  .q.healthy {
    color: var(--green);
    background: color-mix(in srgb, var(--green) 12%, transparent);
  }
  .q.missing {
    color: var(--amber);
    background: color-mix(in srgb, var(--amber) 12%, transparent);
  }

  .relations {
    margin-top: 16px;
    padding-top: 12px;
    border-top: 1px solid var(--line-0);
  }
  .relations.live {
    padding-top: 10px;
  }
  .relations.live .rel-head span {
    max-width: 56%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .rel-head {
    display: flex;
    align-items: baseline;
    gap: 8px;
    margin-bottom: 7px;
  }
  .rel-head strong {
    font-size: 12px;
    color: var(--text-0);
  }
  .rel-head span {
    margin-left: auto;
    font-size: 10px;
    color: var(--text-3);
  }
  .peer-list {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 4px 10px;
  }
  .peer {
    min-width: 0;
    text-align: left;
    background: transparent;
    color: var(--text-0);
    border: 0;
    border-bottom: 1px solid var(--line-0);
    padding: 7px 2px;
    cursor: pointer;
  }
  .peer span,
  .peer small {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .peer span {
    font-size: 11.5px;
    font-weight: 600;
  }
  .peer small {
    margin-top: 2px;
    font-size: 9.5px;
    color: var(--text-3);
  }
  .peer:hover {
    color: var(--accent);
  }
  .rel-note {
    margin-top: 14px;
    padding-top: 10px;
    border-top: 1px solid var(--line-0);
    color: var(--text-3);
    font-size: 10.5px;
    line-height: 1.55;
  }
  .actions {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
    margin-top: 14px;
  }
  .actions button,
  .actions .analyze {
    font: inherit;
    font-size: 12px;
    color: var(--text-0);
    background: rgba(255, 255, 255, 0.06);
    border: 1px solid var(--line-1);
    border-radius: 10px;
    padding: 7px 10px;
    cursor: pointer;
    width: 100%;
    text-align: center;
    text-decoration: none;
  }
  .relation-legend {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 12px;
    margin: 10px 0 2px;
    color: var(--text-3);
    font-size: 10px;
  }
  .relation-legend span {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }
  .relation-legend i {
    display: inline-block;
    width: 14px;
    height: 2px;
    border-radius: 99px;
  }
  .relation-legend i.sector { background: rgb(36, 125, 141); }
  .relation-legend i.ownership { background: rgb(128, 89, 190); }
  .relation-legend i.news { background: rgb(214, 126, 46); }
  .relation-legend i.etf { background: rgb(64, 107, 210); }

  .actions .relations-action {
    grid-column: 1 / -1;
    color: var(--accent);
  }
  .actions button:hover,
  .actions .analyze:hover {
    background: rgba(255, 255, 255, 0.12);
  }

  .asof,
  .note {
    margin: 14px 0 0;
    font-size: 11px;
    color: var(--text-3);
    line-height: 1.6;
  }
  .note {
    color: var(--amber);
  }

  .stock-icon,
  .mini-icon {
    position: relative;
    display: grid;
    place-items: center;
    flex: 0 0 auto;
    overflow: hidden;
    border-radius: 50%;
    color: var(--text-1);
    background: rgba(255,255,255,.07);
    border: 1px solid var(--line-1);
    font-weight: 720;
    font-variant-numeric: tabular-nums;
  }
  .stock-icon { width: 46px; height: 46px; font-size: 14px; }
  .mini-icon { width: 30px; height: 30px; font-size: 10px; }
  .stock-icon img,
  .mini-icon img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
    background: var(--bg-1);
  }
  .peer .peer-id {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .peer .peer-copy {
    display: block;
    min-width: 0;
    flex: 1;
  }
  .peer .peer-copy > span,
  .peer .peer-copy > small {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  @media (max-width: 760px) {
    .panel {
      top: auto;
      left: 0;
      right: 0;
      bottom: 0;
      width: auto;
      max-width: none;
      max-height: 82vh;
      border-radius: 22px 22px 0 0;
      padding: 22px 16px calc(14px + env(safe-area-inset-bottom));
      box-shadow: 0 -18px 48px rgba(0,0,0,.30);
    }
    .panel.relationmap {
      max-height: 38vh;
    }
    /* 모바일에서는 CSS가 열린 바텀시트의 최종 위치를 보증한다. motion spring이
       종목/관계 비동기 갱신과 겹쳐 취소돼도 데스크톱용 translateX(400px)가 남지 않는다. */
    .panel.open {
      transform: translate(0, 0) !important;
      opacity: 1 !important;
    }
    .panel::before {
      content: '';
      position: absolute;
      top: 8px;
      left: 50%;
      width: 42px;
      height: 4px;
      border-radius: 999px;
      transform: translateX(-50%);
      background: color-mix(in srgb, var(--text-3) 55%, transparent);
    }
    .stock-icon { width: 50px; height: 50px; font-size: 15px; }
    h2 { font-size: 21px; }
    .sym { font-size: 11px; }
    .peer-list { grid-template-columns: 1fr 1fr; gap: 2px 12px; }
    .mini-icon { width: 34px; height: 34px; }
    .peer { min-height: 48px; }
    .actions {
      position: sticky;
      bottom: calc(-14px - env(safe-area-inset-bottom));
      z-index: 3;
      background: color-mix(in srgb, var(--glass-bg) 94%, transparent);
      backdrop-filter: blur(16px);
      padding: 10px 0 calc(8px + env(safe-area-inset-bottom));
    }
  }
</style>
