<script lang="ts">
  /**
   * 두 시장 합산(포트폴리오에서 수익으로 옮김 — DESK-1101 §5-5 · §5-10): 서버 계좌 모델의 표시용 원화 환산(`combined`, 두 시장 계좌
   * 주제에 같은 값 — 국장 쪽을 읽는다)을 그대로 — 합산 NAV · 국장 NAV · 미장 NAV, 환율과 기준 시각은 옆 작은 글자. 사이징에 쓰지 않는
   * 값이고 화면은 더하거나 환산하지 않는다. 값이 낡았으면(LIVE 아님) 흐리게.
   */
  import { headClause, reasonText } from '../../blank';
  import { desk } from '../../data/client.svelte';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import { decimalText } from './view';

  const combined = $derived(desk.runtimeAccountKr.env?.data.combined ?? desk.runtimeAccountUs.env?.data.combined ?? null);
</script>

<div class="cmb">
  {#if combined}
    <dl class="readout" class:stale={combined.status !== 'LIVE'}>
      <div><dt>합산 NAV</dt><dd class="tnum">{combined.total ? `${decimalText(combined.total)}원` : '—'}</dd></div>
      <div><dt>국장 NAV</dt><dd class="tnum">{combined.kr_nav ? `${decimalText(combined.kr_nav)}원` : '—'}</dd></div>
      <div><dt>미장 NAV</dt><dd class="tnum">{combined.us_nav ? `${decimalText(combined.us_nav)} USD` : '—'}</dd></div>
    </dl>
    <span class="aside" use:tip={[combined.note, combined.blank_reason].filter(Boolean).join(' · ') || null}
      >환율 {combined.fx?.rate ? decimalText(combined.fx.rate) : '—'}{combined.fx?.as_of ? ` · ${kstStamp(combined.fx.as_of, now.minute)} 기준` : ''}</span
    >
    {#if !combined.total || !combined.kr_nav || !combined.us_nav}
      <!-- 빈 칸("—")이 있으면 서버 사유 머리말을 한 번(2026-11-02 화면 점검: 세 칸 모두 "—" 인데 까닭이 없던 줄) — 문장 전체는 툴팁. -->
      {@const why = headClause(reasonText(combined.blank_reason, combined.status))}
      <p class="why" use:tip={why.tip}>{why.head}</p>
    {/if}
  {:else}
    <p class="why">합산 받는 중</p>
  {/if}
</div>

<style>
  .cmb {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: var(--sp-8) var(--sp-24);
    min-width: 0;
  }

  .readout {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 28px;
    margin: 0;
  }

  .readout div {
    display: grid;
    gap: 1px;
  }

  .readout dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .readout dd {
    margin: 0;
    font: 600 var(--fs-16) / 1.25 var(--f-mono);
    color: var(--ink);
  }

  .readout.stale dd {
    color: var(--ink3);
  }

  .aside {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .why {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  @media (max-width: 760px) {
    .readout {
      display: grid;
      grid-template-columns: repeat(3, minmax(0, 1fr));
      gap: 8px 12px;
    }

    .readout dd {
      font-size: var(--fs-14);
    }
  }
</style>
