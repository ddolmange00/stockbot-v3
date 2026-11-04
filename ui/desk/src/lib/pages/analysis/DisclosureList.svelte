<script lang="ts">
  /**
   * 공시 목록 — 같은 날 같은 제목은 한 줄로 묶고(×N), 요지(해석 생산자의 원문 AI 요약)가 있으면 행마다 한 줄. 요지가 없는 행은
   * 아무것도 덧붙이지 않고, 목록 머리에 한 번만 "요지 — n건 아직 없음"(2026-10-14 개편, 명세 문제 8 — 같은 빈 사유를 100번 쓰지 않는다;
   * 생산 상태·원인은 생산자가 절 단위로 주면 그 문장으로 — 백엔드 공백 G11). 원문 추출 문장·서식·위험도는 행을 펼치면(각 건을 누르면 P-06 원문).
   * 폰(≤ 760px, 2026-10-26 — 날짜 칸 84px 이 제목 폭을 먹던 것): 한 행 = 제목(15px) | 위험도, 그 아래 회색 날짜 · 요지. 펼친 건은 들여쓰기 없음.
   */
  import type { EventRow } from '../../data/briefing';
  import { say } from '../../glossary';
  import { tip } from '../../shell/tooltip.svelte';
  import EventItem from './EventItem.svelte';
  import { groupDisclosures, type DisclosureGroup } from './view';

  let { items, market, symbol, limit = null }: { items: readonly EventRow[]; market: 'KR' | 'US'; symbol: string; limit?: number | null } = $props();

  /** 요지 없는 같은 제목이 날짜만 바꿔 이어지면(3묶음 이상) 한 줄로 접는다 — 날짜 범위 · 건수, 펼치면 각 건. */
  const groups = $derived.by(() => {
    const out: (DisclosureGroup & { from: string | null })[] = [];
    for (const g of groupDisclosures(items)) {
      const last = out.at(-1);
      if (last && last.title === g.title && !last.digest && !g.digest) {
        last.items.push(...g.items);
        last.from = g.date;
        last.runs = (last.runs ?? 1) + 1;
      } else out.push({ ...g, items: [...g.items], from: g.date, runs: 1 });
    }
    // 두 묶음짜리 이음은 다시 날짜별로(접을 만큼 반복이 아님).
    return out.flatMap((g) => ((g.runs ?? 1) >= 3 ? [g] : groupDisclosures(g.items).map((x) => ({ ...x, from: x.date, runs: 1 }))));
  });
  const shown = $derived(limit === null ? groups : groups.slice(0, limit));
  const undigested = $derived(shown.filter((g) => !g.digest).length);
  const day = (d: string | null) => (d ? `${d.slice(5, 7)}.${d.slice(8, 10)}` : '—');
</script>

{#if undigested > 0 && shown.length > 0}
  <p class="nog">요지 — {undigested === shown.length ? '모든 행' : `${undigested}건`} 아직 없음</p>
{/if}
<ul class="dl">
  {#each shown as g (g.key)}
    {@const risk = g.items.find((e) => e.classification?.risk_level)?.classification?.risk_level ?? null}
    {@const kernel = g.items.find((e) => e.kernel)?.kernel ?? null}
    {@const effects = (kernel?.effects ?? []).filter((e) => e !== 'NONE' && e !== 'EXCLUDED')}
    {@const cash = kernel?.cash_per_share ? (kernel.cash_merger ? `현금 합병 계약 $${kernel.cash_per_share} — 진행 중이면 진입 제외` : `주당 현금 $${kernel.cash_per_share}`) : null}
    <li>
      <details>
        <summary>
          <span class="d tnum" class:range={(g.runs ?? 1) >= 3} use:tip={(g.runs ?? 1) >= 3 ? `${g.from} ~ ${g.date} · ${g.runs}일` : g.date}>{(g.runs ?? 1) >= 3 ? `${day(g.from)}~${day(g.date)}` : day(g.date)}</span>
          <span class="t">{g.title}{#if g.items.length > 1}<span class="n"> ×{g.items.length}</span>{/if}{#if kernel && effects.length}<span class="rule" class:hard={effects.some((e) => e === 'BLOCKS_ENTRY' || e === 'EXITS' || e === 'FREEZES')} use:tip={`러너 공시 규칙 — ${say('disclosureCategory', kernel.category, '분류 이름 없음')} · 제목 분류(보유 로트에 한 일은 자동매매에서)`}> · {effects.map((e) => say('disclosureEffect', e, '규칙 효과')).join(' · ')}</span>{/if}{#if cash}<span class="rule hard"> · {cash}</span>{/if}</span>
          {#if risk && risk !== 'INFO'}<span class="risk">{say('risk', risk, risk)}</span>{/if}
          {#if g.digest}<span class="g">{g.digest}</span>{/if}
        </summary>
        <div class="items">
          {#each g.items as ev (ev.id)}
            <EventItem event={ev} {market} {symbol} />
          {/each}
        </div>
      </details>
    </li>
  {:else}
    <li class="none">공시 없음</li>
  {/each}
</ul>

<style>
  .dl {
    display: grid;
    min-width: 0;
  }

  li {
    border-bottom: 1px solid var(--line);
  }

  .rule {
    font-size: var(--fs-12);
    color: var(--ink2);
    white-space: nowrap;
  }

  .rule.hard {
    color: var(--warn);
  }

  summary {
    display: grid;
    grid-template-columns: 84px minmax(0, 1fr) auto;
    column-gap: 10px;
    row-gap: 2px;
    padding: 8px 0;
    cursor: pointer;
    list-style: none;
  }

  summary::-webkit-details-marker {
    display: none;
  }

  .d {
    font-size: var(--fs-12);
    color: var(--ink3);
    line-height: 20px;
  }

  .t {
    font-size: var(--fs-14);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .n {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .risk {
    font-size: var(--fs-12);
    color: var(--ink);
  }

  .g {
    grid-column: 2 / -1;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .nog {
    margin-bottom: 4px;
    font-size: var(--fs-12);
    color: var(--ink3);
    text-decoration: underline dotted;
    text-underline-offset: 3px;
  }

  details[open] summary .t {
    font-weight: 500;
  }

  .items {
    padding: 0 0 8px 94px;
  }

  .none {
    padding: 8px 0;
    font-size: var(--fs-13);
    color: var(--ink3);
    border: 0;
  }

  @media (max-width: 640px) {
    .items {
      padding-left: 0;
    }
  }

  @media (max-width: 760px) {
    summary {
      grid-template-columns: minmax(0, 1fr) auto;
      padding: 10px 0;
      min-height: 44px;
    }

    .t {
      grid-column: 1;
      grid-row: 1;
      font-size: 15px;
    }

    .risk {
      grid-column: 2;
      grid-row: 1;
      font-size: 13px;
    }

    .d {
      grid-column: 1 / -1;
      grid-row: 2;
      font-size: 13px;
      line-height: 18px;
    }

    .g {
      grid-column: 1 / -1;
      font-size: 14px;
    }

    .rule,
    .n,
    .nog {
      font-size: 13px;
    }

    .items {
      padding-left: 0;
    }
  }
</style>
