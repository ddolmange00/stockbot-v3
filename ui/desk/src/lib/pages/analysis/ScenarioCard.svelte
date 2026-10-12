<script lang="ts">
  /**
   * 시나리오 카드(§5.4 A2) — 러너가 이미 산출한 시나리오를 그대로(같은 근거): 진입 조건 · 무효화/손절 · 목표 · 현재가와의 거리 ·
   * 필요한 확인 · 유효기간 · 봇 상태. 화면은 레벨을 계산하지 않는다 — 현재가와 각 레벨까지의 거리는 러너 표시 평가(세대 10,
   * `current`·`distance`)를 그대로 옮기고, 없으면 서버 사유(옛 모델이면 서버 공백 줄).
   * 카드를 누르면 P-02(러너 후보·시나리오 드로어). 칸 글자(A·B·C)는 서버가 준 순서 위치일 뿐 등급이 아니다.
   */
  import type { ScenarioCard } from '../../data/instrument';
  import type { Gap } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import Term from '../../widgets/Term.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import { decimalText, distanceCell, gapOf, markCell, untilText } from '../auto/view';

  let { card, gaps, active = false }: { card: ScenarioCard; gaps: readonly Gap[]; active?: boolean } = $props();

  const c = $derived(card.candidate);
  const s = $derived(c.scenario);
  const distance = $derived(gapOf(gaps, 'entry_distance_pct'));
  const cur = $derived(markCell(c.current, now.ms));
  const toEntry = $derived(distanceCell(c.distance?.entry ?? null, c.distance));
  const toStop = $derived(distanceCell(c.distance?.stop ?? null, c.distance));
  const toTarget = $derived(distanceCell(c.distance?.target ?? null, c.distance));

  function open(event: Event) {
    overlays.open('drawer', { type: 'runtimeCandidate', id: c.candidate_id }, { returnFocus: event.currentTarget as HTMLElement });
  }
</script>

<article class="card" class:active data-slot={card.slot}>
  <button type="button" class="head" onclick={open} aria-label="시나리오 {card.slot} 자세히 — {c.strategy_id}">
    <span class="slot mono">{card.slot}</span>
    <span class="strat">{c.strategy_id} <span class="mono ver">{c.strategy_version}</span></span>
    <span class="hz"><Term domain="horizon" code={c.horizon} /></span>
    <span class="state">
      <Term domain="candidateState" code={c.state} />{#if c.entry_state} · <Term domain="entryState" code={c.entry_state} />{/if}
    </span>
  </button>
  {#if s}
    <dl class="kv">
      <div>
        <dt>현재가(러너)</dt>
        <dd>
          <span class="px tnum" class:stale={cur.stale} use:tip={cur.tip}>{cur.text}</span>
          {#if c.distance}<span class="dim tnum">진입까지 <span use:tip={toEntry.tip}>{toEntry.text}</span> · 손절까지 <span use:tip={toStop.tip}>{toStop.text}</span> · 목표까지 <span use:tip={toTarget.tip}>{toTarget.text}</span></span>{/if}
        </dd>
      </div>
      <div>
        <dt>진입 조건</dt>
        <dd>
          <span class="px tnum">{decimalText(s.entry)}</span>
          <span class="dim">{s.wait_label}</span>
          {#if s.market_sentence}<span class="sent">{s.market_sentence}</span>{/if}
        </dd>
      </div>
      {#if s.structure_floor}
        <div>
          <dt>무효선 X</dt>
          <dd><span class="px tnum">{decimalText(s.structure_floor)}</span><span class="dim">시나리오가 얼린 구조 레벨 — 종가 이탈이 주된 무효 기준</span></dd>
        </div>
      {/if}
      <div>
        <dt>{s.structure_floor ? '하드 손절 H' : '무효화·손절'}</dt>
        <dd>
          <span class="px tnum">{s.stop ? decimalText(s.stop) : '손절 가격 없음'}</span>
          {#each s.invalidation as inv, i (i)}
            <span class="dim"><Term domain="invalidation" code={inv.kind} /> · <span class="mono">{inv.spec}</span></span>
          {/each}
        </dd>
      </div>
      <div>
        <dt>목표</dt>
        <dd class="px tnum">{s.target ? decimalText(s.target) : '목표 가격 없음'}</dd>
      </div>
      <div>
        <dt>필요한 확인</dt>
        <dd>{s.entry_opportunities.length ? s.entry_opportunities.join(' · ') : '—'}</dd>
      </div>
      <div>
        <dt>유효기간</dt>
        <dd class="tnum">{s.expiry_at ? `${kstStamp(s.expiry_at, now.ms)} · ${untilText(s.expiry_at, now.ms)}` : '만료 시각 없음'}</dd>
      </div>
    </dl>
    {#if distance}<ContractGap field="현재가와의 거리" reason={distance.reason} compact />{/if}
    <p class="foot mono">{s.scenario_id} · 개정 {s.revision} · {s.policy_version}</p>
  {/if}
  {#if c.last_why_not}<p class="why">마지막 미진입 판단 — <Term domain="noTrade" code={c.last_why_not} /></p>{/if}
</article>

<style>
  .card {
    display: grid;
    gap: 8px;
    min-width: 0;
    padding: 12px 0 14px;
    border-top: 1px solid var(--line);
  }

  .card.active {
    border-top-color: var(--ink);
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
    text-align: left;
    color: var(--ink);
  }

  .head:hover .strat {
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .stale {
    color: var(--ink);
  }

  .slot {
    font-size: var(--fs-16);
    font-weight: 600;
    color: var(--ink);
  }

  .strat {
    font-size: var(--fs-15);
    font-weight: 600;
  }

  .ver,
  .hz,
  .state {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .kv {
    display: grid;
    gap: 6px;
    font-size: var(--fs-14);
  }

  .kv div {
    display: grid;
    grid-template-columns: 88px 1fr;
    gap: 8px;
  }

  dt {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  dd {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 8px;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .px {
    color: var(--ink);
    font-weight: 600;
  }

  .dim {
    color: var(--ink2);
  }

  .sent {
    flex-basis: 100%;
    color: var(--ink2);
  }

  .foot,
  .why {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }
</style>
