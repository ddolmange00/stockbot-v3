<script lang="ts">
  /**
   * 봇 목록 서브탭(워치 · 후보 — DESK-1018 §3.7, `ui.lists.v1`). 워치 = 시나리오가 살아 있으나 오늘 진입가 근처가 아닌 종목,
   * 후보 = 오늘 장중 관찰(무장 · 발화 · 주문 대기). 목록 사이 이동은 서버(러너 등록부 `runner_candidate_list_event.v1`)의 사유 그대로 —
   * 오늘 빠진 종목은 회색 줄로 하루 남는다. 서버가 아직 싣지 않는 것(첫 거르개 판정 · 무장선 거리)은 계약 공백 줄.
   */
  import { droppedToday } from '../../data/lists';
  import { exposeLive } from '../../data/client.svelte';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import Section from '../auto/Section.svelte';
  import ListTable from './ListTable.svelte';
  import { listsQuery } from './listsQuery.svelte';
  import { discoverState as st } from './state.svelte';

  /** `toolbar` = 시장 고르기 줄을 이 탭이 그릴지(후보 탭 안에 들어가면 그 탭의 시장 고르기를 쓴다). */
  let { kind, toolbar = true }: { kind: 'WATCH' | 'CANDIDATE'; toolbar?: boolean } = $props();

  $effect(() => listsQuery.follow(st.market));

  const env = $derived(listsQuery.env[st.market]);
  const d = $derived(env?.data ?? null);
  const block = $derived(d ? (kind === 'WATCH' ? d.watch : d.candidate) : null);
  const dropped = $derived(d && block?.items ? droppedToday(d.moves ?? [], kind, block.items) : []);
  const title = $derived(kind === 'WATCH' ? '워치' : '오늘 후보');

  // 보이는 종목을 수집기가 오늘 분봉으로 받게 알린다(수요 알림만 — 판정 · 주문과 무관, 관심 탭과 같은 길).
  $effect(() => {
    const rows = block?.items ?? null;
    if (!rows?.length) return;
    return exposeLive('LIST', rows.map((r) => ({ market: st.market, symbol: r.symbol })));
  });
</script>

{#if toolbar}
<div class="bar">
  <Segmented
    label="시장"
    options={[
      { id: 'KR', label: '국장' },
      { id: 'US', label: '미장' },
    ]}
    value={st.market}
    onchange={(id) => (st.market = id as 'KR' | 'US')}
  />
  {#if d?.as_of}<span class="dim">러너 게시 {kstStamp(d.as_of, now.minute)}</span>{/if}
</div>
{/if}

{#if listsQuery.error[st.market] && !d}
  <p class="warn">목록을 받지 못함 — {listsQuery.error[st.market]}</p>
{:else if !d || !block}
  <SkLines lines={8} />
{:else}
  <Section id="ls-{kind.toLowerCase()}" title={title} meta={block.items === null ? { tone: 'warn', text: '러너 목록을 읽지 못함' } : { tone: 'muted', text: `${block.items.length}행${dropped.length ? ` · 오늘 빠짐 ${dropped.length}` : ''}` }}>
    {#if block.items === null}
      <p class="warn">{block.blank_reason ?? '러너 목록을 읽지 못함 — 서버가 사유를 싣지 않음'}</p>
    {:else if block.items.length === 0 && dropped.length === 0}
      <p class="blank">{block.blank_reason ?? `${title}에 오른 종목 없음`}</p>
    {:else}
      <ListTable market={d.market} rows={block.items} {dropped} label="{title} 목록" />
    {/if}
    {#if d.moves === null}<p class="warn">오늘 빠진 종목을 보이지 못함 — {d.moves_blank_reason ?? '이동 기록을 읽지 못함'}</p>{/if}
    {#if listsQuery.error[st.market]}<p class="warn">새로 받지 못함(지난 답) — {listsQuery.error[st.market]}</p>{/if}
  </Section>
  {#each d.gaps as g (g.field)}<ContractGap field={g.field} reason={g.reason} compact />{/each}
  {#if d.row_defects.length}
    <details class="defects">
      <summary>러너 DB 에서 읽지 못한 행 {d.row_defects.length}건 제외</summary>
      <ul>{#each d.row_defects as x, i (i)}<li>{x.table} · {x.key} — {x.reason}</li>{/each}</ul>
    </details>
  {/if}
{/if}

<style>
  .bar {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 12px;
    align-items: center;
    padding: 4px 0 8px;
  }

  .dim,
  .blank,
  .defects {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .warn {
    color: var(--warn, var(--ink2));
    font-size: var(--fs-12);
  }
</style>
