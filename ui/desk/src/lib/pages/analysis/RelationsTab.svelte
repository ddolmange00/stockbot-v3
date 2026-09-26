<script lang="ts">
  /**
   * 관계·섹터 탭(§5.4) — 이 종목의 섹터 사실(섹터·업종·섹터 내 시총 순위) + 주요 주주(지분 관계의 원문) · 관계망 그래프와 섹터 동료 표는
   * 조회 모델이 없어 서버 공백 줄(지도·자료실 단계). 관계선은 관측 맥락이지 인과·신호가 아니다(V108 계약 유지).
   */
  import type { RelationsBody } from '../../data/instrument';
  import Blank from '../../widgets/state/Blank.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Section from '../auto/Section.svelte';
  import ValueView from '../brief/ValueView.svelte';
  import { ANALYSIS_KEY_LABELS } from './view';

  let { body }: { body: RelationsBody } = $props();
  const s = $derived(body.sector);
</script>

<div class="stack">
  <Section id="rel-sector" eyebrow="R1" title="섹터">
    <dl class="read">
      <div><dt>섹터</dt><dd>{s.sector ?? '—'}</dd></div>
      <div><dt>업종</dt><dd>{s.industry ?? '—'}{s.industry_code ? ` (${s.industry_code})` : ''}</dd></div>
      <div><dt>섹터 내 시총 순위</dt><dd class="tnum">{s.sector_rank !== null ? `${s.sector_rank} / ${s.sector_peer_count ?? '—'}` : '—'}{s.rank_asof ? ` · 기준 ${s.rank_asof}` : ''}</dd></div>
    </dl>
    {#if s.rank_blank_reason}<p class="why">순위 — {s.rank_blank_reason}</p>{/if}
    <ContractGap field="섹터 동료 표" reason={body.peers_blank_reason} />
  </Section>

  <Section id="rel-graph" eyebrow="R2" title="관계망(1단계)">
    <ContractGap field="관계망" reason={body.graph_blank_reason} />
    <p class="why">관계선은 관측 맥락이지 인과·신호가 아니다.</p>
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
</style>
