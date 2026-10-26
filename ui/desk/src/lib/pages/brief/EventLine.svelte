<script lang="ts" module>
  import type { EventType } from '../../data/briefing';

  export const EVENT_TYPE_LABEL: Record<EventType, string> = {
    DISCLOSURE: '공시',
    NEWS: '뉴스',
    FIGURE: '인물',
    OWNERSHIP: '지분',
  };
</script>

<script lang="ts">
  /**
   * 사건 한 행(최소 높이 = --feed-row-h, 골격 SkFeed 와 같은 4줄 구성 · 제목·해석은 말줄임 없이 줄을 바꿔 행이 늘어난다) — 시각·유형·출처·중요도·분류 칩 / 제목 / 4단 해석 / 종목 칩.
   * 해석은 원문 기반 칸의 첫 줄만 잇는다(무엇 = 제목이라 뒤 세 칸, event.ts). 원문 줄이 없으면 생산자 사유 원문을 흐리게.
   * 제목 → P-06, 종목 칩 → P-01.
   */
  import { NO_REASON } from '../../blank';
  import type { EventRow } from '../../data/briefing';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import { say, UNKNOWN_TERM } from '../../glossary';
  import { viewport } from '../../shell/viewport.svelte';
  import { oneLine } from './event';
  import TextRow from '../../widgets/TextRow.svelte';

  /** `brief` = 폰 구획 요약(제목 + 회색 한 줄만). 넓은 화면에서는 쓰지 않는다. */
  let { event, brief = false }: { event: EventRow; brief?: boolean } = $props();

  // ─── 폰(2026-10-26 폰 문법) — 머리 칩 줄 대신 회색 한 줄, 종목은 이름 있는 것만 이름 단추(누름 높이 44px), 이름 없는 코드는 "외 n"에 센다 ───
  const phoneWhen = $derived(event.at ? kstStamp(event.at, now.minute).replace(/:\d\d$/, '') : (event.date ?? (event.filed_date ? `제출 ${event.filed_date}` : null)));
  /** 분류 말 — 용어집이 모르는 코드면 싣지 않는다("설명이 아직 없는 값" 표지를 화면에 두지 않음). */
  const phoneCategory = $derived.by(() => {
    const label = event.classification?.category_label;
    if (!label) return null;
    const text = say('category', label, label);
    return text === UNKNOWN_TERM ? null : text;
  });
  const phoneLine = $derived(
    [phoneWhen, EVENT_TYPE_LABEL[event.type], event.importance ? say('importance', event.importance, event.importance) : null, brief ? null : phoneCategory, brief ? null : (event.source?.name ?? null)]
      .filter(Boolean)
      .join(' · '),
  );
  const named = $derived(event.symbols.filter((s) => s.name));
  const unnamed = $derived(event.symbols.length - named.length);

  // 시각 문구는 분 박자(now.minute)로만 — 행마다 매초 다시 계산하지 않는다(날짜가 오늘인지만 바뀌는 표기).
  const when = $derived(
    event.at ? kstStamp(event.at, now.minute) : (event.date ?? (event.filed_date ? `제출 ${event.filed_date}` : '시각 없음')),
  );
  const said = $derived(oneLine(event.interpretation, event.reaction));
  /**
   * 원문 줄이 없을 때 = 해석의 사유 원문(없으면 행의 사유 — 뉴스는 "기사 본문 미수집 …") + 문서·AI 요약 상태(서버 필드를 화면 말로 —
   * 사유 문장에는 코드가 없다).
   */
  const why = $derived.by(() => {
    const i = event.interpretation;
    const states = [
      i?.document_status ? `문서 ${say('document', i.document_status, i.document_status)}` : null,
      i?.status ? `AI 요약 ${say('status', i.status, i.status)}` : null,
    ].filter(Boolean);
    const base = i?.blank_reason ?? event.blank_reason;
    return base === null ? null : `${base}${states.length ? ` (${states.join(' · ')})` : ''}`;
  });
  /**
   * 행에 보이는 사유 = 첫 마디만(2026-09-28 폰 점검 — 줄바꿈을 풀자 같은 사유 문장이 행마다 3~4줄로 되풀이됨. 주의 문구 최소화).
   * 전체 사유는 툴팁 · 이벤트 모달.
   */
  const whyShort = $derived(why === null ? null : why.split(' · ')[0]);

  function openEvent() {
    overlays.open('modal', { type: 'event', source: 'events', id: event.id });
  }

  function openSymbol(market: string | null, code: string) {
    if (market) overlays.open('drawer', { type: 'symbol', market, code });
  }
</script>

{#if viewport.narrow && brief}
  <TextRow title={event.title ?? '제목 없음'} line={phoneLine} onopen={openEvent} />
{:else if viewport.narrow}
  <!-- 폰 시트 = 제목 · 회색 한 줄(시각 · 유형 · 중요도 · 분류 · 출처) · 해석 한 줄 · 종목 이름 단추. -->
  <div class="evp">
    <button type="button" class="ph" onclick={openEvent}>
      <span class="pt">{event.title ?? '제목 없음'}</span>
      <span class="pl">{phoneLine}</span>
    </button>
    {#if said}
      <p class="pi">{said}</p>
    {:else if whyShort}
      <p class="pi dim">{whyShort}</p>
    {/if}
    {#if named.length}
      <p class="ps">
        {#each named.slice(0, 4) as s, i (i)}
          <button type="button" class="sym" disabled={!s.market} onclick={() => openSymbol(s.market, s.code)}>{s.name}</button>
        {/each}
        {#if named.length > 4 || unnamed > 0}<span class="more">외 {Math.max(0, named.length - 4) + unnamed}</span>{/if}
      </p>
    {/if}
  </div>
{:else}
<div class="ev">
  <p class="meta">
    <span class="tnum">{when}</span>
    <span class="type">{EVENT_TYPE_LABEL[event.type]}</span>
    {#if event.market}<span class="mkt">{event.market}</span>{/if}
    {#if event.importance}<span class="imp">{say('importance', event.importance, event.importance)}</span>{/if}
    {#if event.classification?.category_label}<span class="cls">{say('category', event.classification.category_label, event.classification.category_label)}</span>{/if}
    {#if event.source?.name}<span class="src">{event.source.name}</span>{/if}
  </p>
  <button type="button" class="title" onclick={openEvent}>{event.title ?? event.id}</button>
  {#if said}
    <p class="interp" use:tip={said}>{said}</p>
  {:else}
    <p class="interp dim" use:tip={why}>{whyShort ?? `해석 칸 — ${NO_REASON}`}</p>
  {/if}
  <p class="chips">
    {#each event.symbols.slice(0, 4) as s, i (i)}
      <button type="button" class="chip" disabled={!s.market} onclick={() => openSymbol(s.market, s.code)} use:tip={s.market ? null : `종목 시장 — ${NO_REASON} · 퀵 드로어를 열 수 없음`}>
        {s.name ?? s.code}
      </button>
    {/each}
    {#if event.symbols.length > 4}<span class="more">외 {event.symbols.length - 4}</span>{/if}
  </p>
</div>
{/if}

<style>
  /* 폰 시트의 사건 한 행(넓은 화면에서는 그려지지 않는다). */
  .evp {
    display: grid;
    gap: 4px;
    padding: 12px 0;
    border-bottom: 1px solid var(--line);
    min-width: 0;
  }

  .ph {
    display: grid;
    gap: 4px;
    text-align: left;
    color: var(--ink);
  }

  .pt {
    font-size: 16px;
    font-weight: 500;
    line-height: 1.4;
    word-break: keep-all;
    overflow-wrap: anywhere;
  }

  .pl {
    font-size: 14px;
    line-height: 1.4;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .pi {
    font-size: 14px;
    line-height: 1.5;
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .pi.dim {
    color: var(--ink3);
  }

  .ps {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0 16px;
  }

  .sym {
    min-height: 44px;
    font-size: 15px;
    color: var(--ink2);
    text-decoration: underline;
    text-decoration-color: var(--line2);
    text-underline-offset: 4px;
  }

  .ps .more {
    font-size: var(--fs-aux);
  }

  .ev {
    min-height: var(--feed-row-h);
    display: grid;
    align-content: center;
    gap: 2px;
    padding: 6px 0;
    min-width: 0;
  }

  .meta,
  .chips {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
  }

  .meta {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .type,
  .imp,
  .cls {
    padding: 0 4px;
    border-radius: 2px;
    background: var(--s2);
    color: var(--ink2);
    line-height: 14px;
  }

  .imp {
    color: var(--ink);
  }

  .mkt {
    font-family: var(--f-mono);
  }

  .src {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .title {
    min-width: 0;
    text-align: left;
    font-size: var(--fs-14);
    font-weight: 500;
    line-height: 1.45;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .title:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .interp {
    font-size: var(--fs-13);
    line-height: 1.45;
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .interp.dim {
    color: var(--ink3);
  }

  .chip {
    flex: none;
    height: 18px;
    padding: 0 6px;
    font-size: var(--fs-12);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    color: var(--ink2);
  }

  .chip:hover:not(:disabled) {
    color: var(--ink);
    background: var(--s2);
  }

  .more {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  /*
   * 폰(2026-09-28 대표님 — 말줄임 금지, 잘리면 줄바꿈): 고정 행 높이 · 한 줄 말줄임을 풀고 제목 · 해석 · 머리줄 · 칩이 줄을 바꾼다.
   * 폰은 툴팁(마우스 올림)으로 잘린 나머지를 볼 수 없다.
   */
  @media (max-width: 760px) {
    .ev {
      height: auto;
      min-height: var(--feed-row-h);
      grid-template-rows: none;
      gap: 4px;
      padding: 8px 0;
    }

    .meta,
    .chips {
      flex-wrap: wrap;
      row-gap: 4px;
      overflow: visible;
      white-space: normal;
    }

    .chips:empty {
      display: none;
    }

    .src,
    .title,
    .interp {
      overflow: visible;
      white-space: normal;
      text-overflow: clip;
      overflow-wrap: anywhere;
    }

    .title,
    .interp {
      line-height: 1.45;
    }
  }
</style>
