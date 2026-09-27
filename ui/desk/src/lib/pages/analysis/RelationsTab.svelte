<script lang="ts">
  /**
   * 관계·섹터 탭(§5.4) — 이 종목의 섹터 사실(분석 정본: 섹터·업종·섹터 내 시총 순위) + 주요 주주(지분 관계의 원문) ·
   * 섹터 동료 표와 관계망(1단계)은 §21 `ui.relationship_graph.v1`(2단계, 요청 한 번 — 지도 관계망과 같은 모델)을 그대로 보인다:
   * 묶음마다 다른 종목 시총 큰 순 20(서버 선별) · 연계 자산. 받지 못하면 그 사유와 분석 정본 모델이 선언한 공백 줄.
   * 관계선은 관측 맥락이지 인과·신호가 아니다(V108 계약 유지).
   */
  import type { RelationshipGraphData } from '../../data/atlas';
  import { requestRelations } from '../../data/client.svelte';
  import type { RelationsBody } from '../../data/instrument';
  import { describeError, type RelationsOutcome } from '../../data/protocol';
  import type { RuntimeMarket } from '../../data/runtime';
  import { analysisPath } from '../../nav';
  import { router } from '../../router.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Section from '../auto/Section.svelte';
  import { groupLabel, mcapText } from '../atlas/view';
  import ValueView from '../brief/ValueView.svelte';
  import { ANALYSIS_KEY_LABELS } from './view';

  let { body, market, symbol }: { body: RelationsBody; market: RuntimeMarket; symbol: string } = $props();
  const s = $derived(body.sector);

  const KIND_WORD: Record<string, string> = { SECTOR: '같은 업종', INDUSTRY: '같은 세부 업종', SECTOR_ETF: '같은 섹터 ETF' };

  let result = $state<{ key: string; outcome: RelationsOutcome | 'pending' } | null>(null);
  $effect(() => {
    const key = `${market}:${symbol}`;
    let live = true;
    result = { key, outcome: 'pending' };
    requestRelations({ market, code: symbol, depth: 2 }).then((outcome) => {
      if (live) result = { key, outcome };
    });
    return () => {
      live = false;
    };
  });

  const graph = $derived<RelationshipGraphData | null>(result && result.outcome !== 'pending' && result.outcome.kind === 'ready' ? result.outcome.env.data : null);
  const failure = $derived(result && result.outcome !== 'pending' && result.outcome.kind === 'error' ? describeError(result.outcome.error) : null);
</script>

<div class="stack">
  <Section id="rel-sector" eyebrow="R1" title="섹터">
    <dl class="read">
      <div><dt>섹터</dt><dd>{s.sector ?? '—'}</dd></div>
      <div><dt>업종</dt><dd>{s.industry ?? '—'}{s.industry_code ? ` (${s.industry_code})` : ''}</dd></div>
      <div><dt>섹터 내 시총 순위</dt><dd class="tnum">{s.sector_rank !== null ? `${s.sector_rank} / ${s.sector_peer_count ?? '—'}` : '—'}{s.rank_asof ? ` · 기준 ${s.rank_asof}` : ''}</dd></div>
    </dl>
    {#if s.rank_blank_reason}<p class="why">순위 — {s.rank_blank_reason}</p>{/if}
    <h3 class="h3">섹터 동료 <span class="why">· 지도 명부의 같은 묶음 · 시총 큰 순 20(서버 선별)</span></h3>
    {#if graph}
      {#each graph.groups as g (g.id)}
        <p class="gl">{KIND_WORD[g.kind] ?? g.kind} · {groupLabel(g)}{g.connects ? ` · 다른 종목 ${g.peer_count.toLocaleString('ko-KR')}` : ''}</p>
        {#if !g.connects}
          <p class="why">{g.blank_reason ?? '잇지 않는 묶음'}</p>
        {:else if g.members.length === 0}
          <p class="why">같은 묶음의 다른 종목 없음</p>
        {:else}
          <ul class="peers">
            {#each g.members as m (m.code)}
              <li>
                <button type="button" class="link" onclick={() => router.navigate(analysisPath(market, m.code, 'relations'))}>{m.name}</button>
                <span class="mono dim">{m.code}</span>
                <span class="tnum dim">{mcapText(m.mcap, graph.center.mcap_unit) ?? '시총 없음'}</span>
              </li>
            {/each}
          </ul>
          {#if g.members_truncated}<p class="why">나머지 {g.peer_count - g.members.length}종목은 지도 관계망에서</p>{/if}
        {/if}
      {:else}
        <p class="why">소속 묶음 없음</p>
      {/each}
    {:else if failure}
      <p class="why">관계망 조회 실패 — {failure}</p>
      <ContractGap field="섹터 동료 표" reason={body.peers_blank_reason} />
    {:else}
      <SkLines lines={4} />
    {/if}
  </Section>

  <Section id="rel-graph" eyebrow="R2" title="관계망(1단계)">
    {#if graph}
      <dl class="read">
        <div><dt>업종</dt><dd>{groupLabel(graph.center.sector)}</dd></div>
        <div><dt>세부 업종</dt><dd>{graph.center.industry ? groupLabel(graph.center.industry) : (graph.center.industry_blank_reason ?? '—')}</dd></div>
        <div><dt>섹터 ETF</dt><dd>{graph.center.fund ? groupLabel(graph.center.fund) : (graph.center.fund_blank_reason ?? '—')}</dd></div>
      </dl>
      {#each graph.links as l (l.relation_id)}
        <p class="gl">연계 자산{l.label ? ` · ${l.label}` : ''} — {l.other.name ?? l.other.code} <span class="mono dim">{l.other.code}</span>{#if l.evidence_url} · <a href={l.evidence_url} target="_blank" rel="noreferrer noopener">근거 ↗</a>{/if}</p>
      {:else}
        <p class="why">연계 자산 — {graph.links_blank_reason ?? '없음'}</p>
      {/each}
      {#each graph.gaps as g (g.field)}<ContractGap field={g.field} reason={g.reason} compact />{/each}
    {:else if failure}
      <ContractGap field="관계망" reason={body.graph_blank_reason} />
    {/if}
    <p class="why">관계선은 같은 묶음 소속일 뿐 — 관측 맥락이지 인과·신호가 아니다.</p>
  </Section>

  <Section id="rel-holders" eyebrow="R3" title="주요 주주 · 지분 관계(원문)">
    {#if body.major_holders.value !== null && !(Array.isArray(body.major_holders.value) && body.major_holders.value.length === 0)}
      <ValueView value={body.major_holders.value} labels={ANALYSIS_KEY_LABELS} />
    {:else}
      <Blank reason={body.major_holders.blank_reason} />
    {/if}
  </Section>
</div>

<style>
  .stack {
    display: grid;
    gap: var(--sp-24);
  }

  .read {
    display: grid;
    gap: 4px;
    max-width: 560px;
  }

  .read div {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    min-height: var(--kv-row-h);
    align-items: baseline;
    border-bottom: 1px solid var(--line);
  }

  dt {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  dd {
    font-size: var(--fs-14);
    color: var(--ink);
    text-align: right;
  }

  .why {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .h3 {
    margin: 16px 0 6px;
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
  }

  .gl {
    margin-top: 8px;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .peers {
    display: grid;
    gap: 2px;
    padding: 0;
    margin: 4px 0 0;
    list-style: none;
    max-width: 560px;
  }

  .peers li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto auto;
    gap: 10px;
    align-items: baseline;
    font-size: var(--fs-13);
    border-bottom: 1px solid var(--line);
  }

  .dim {
    color: var(--ink3);
  }

  .link {
    padding: 0;
    font: inherit;
    text-align: left;
    color: var(--ink);
    background: none;
    border: 0;
    cursor: pointer;
    overflow-wrap: anywhere;
  }

  .link:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
</style>
