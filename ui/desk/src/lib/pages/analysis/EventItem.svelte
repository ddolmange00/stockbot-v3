<script lang="ts">
  /**
   * 종목 공시·뉴스 한 행(§5.4 공시·뉴스 탭 · 종합 A3) — 해석 먼저: 제목 → 원문 기반 한 줄(핵심 변화·의미) → 위험도 → 서식.
   * 원문 줄이 없으면 생산자 사유 원문을 흐리게(공시만 — 뉴스의 "본문 미수집" 사유는 행마다 반복하지 않는다). 제목을 누르면 P-06.
   */
  import type { EventRow } from '../../data/briefing';
  import { kstStamp } from '../../format';
  import { say, sourceName } from '../../glossary';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { EVENT_TYPE_LABEL } from '../brief/EventLine.svelte';
  import { lateLine, oneLine } from '../brief/event';
  import { tip } from '../../shell/tooltip.svelte';

  let { event, market, symbol }: { event: EventRow; market: 'KR' | 'US'; symbol: string } = $props();

  const when = $derived(event.at ? kstStamp(event.at, now.minute) : event.filed_date ? `접수일 ${event.filed_date}` : (event.date ?? '시각 없음'));
  const said = $derived(oneLine(event.interpretation, event.reaction));
  // ② 뉴스 v1(정민님 2026-10-13): 받은 시각과 늦은 기사 표지 — 서버 사실만, 판정 없음.
  const lt = $derived(event.type === 'NEWS' ? lateLine(event.late, event.late_blank_reason) : null);
  const why = $derived.by(() => {
    const i = event.interpretation;
    const doc = i?.document_status ? ` (문서 ${say('document', i.document_status, i.document_status)})` : '';
    const base = i?.blank_reason ?? event.blank_reason;
    return base === null ? null : `${base}${doc}`;
  });

  function open(e: Event) {
    overlays.open('modal', { type: 'instrumentEvent', market, symbol, id: event.id }, { returnFocus: e.currentTarget as HTMLElement });
  }
</script>

<div class="ev">
  <p class="meta">
    <span class="tnum">{when}</span>
    <span>{EVENT_TYPE_LABEL[event.type]}</span>
    {#if event.source?.name}<span>{sourceName(event.source.name)}</span>{/if}
    {#if event.type === 'NEWS' && event.seen_at}<span class="tnum" use:tip={event.seen_at_basis ?? null}>받음 {kstStamp(event.seen_at, now.minute)}</span>{/if}
    {#if event.classification?.risk_level && event.classification.risk_level !== 'INFO'}<span class="chip risk">{say('risk', event.classification.risk_level, event.classification.risk_level)}</span>{/if}
  </p>
  <button type="button" class="title" onclick={open}>{event.title ?? event.id}</button>
  {#if lt}<p class="late" class:on={lt.late} use:tip={lt.tip}>{lt.text}</p>{/if}
  {#if said}
    <p class="said">{said}</p>
  {:else if why && event.type !== 'NEWS'}
    <p class="why">{why}</p>
  {/if}
  {#if said && event.interpretation?.summary_status && event.interpretation.summary_status !== 'CURRENT'}
    <p class="why">공시 사실 재판정 반영 · 새 설명 재생성 대기</p>
  {/if}
</div>

<style>
  .ev {
    display: grid;
    gap: 4px;
    min-width: 0;
    padding: 10px 0;
    border-top: 1px solid var(--line);
  }

  .meta {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 10px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  /* ② 늦은 기사 표지 — 무채색, 늦은 기사만 한 단계 진하게(판정 아닌 사실 표지). */
  .late {
    margin: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .late.on {
    color: var(--ink2);
  }

  .chip {
    padding: 0 4px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    color: var(--ink2);
  }

  .risk {
    color: var(--ink);
  }

  .title {
    text-align: left;
    font-size: var(--fs-15);
    font-weight: 500;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .title:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .said {
    font-size: var(--fs-14);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .why {
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }
</style>
