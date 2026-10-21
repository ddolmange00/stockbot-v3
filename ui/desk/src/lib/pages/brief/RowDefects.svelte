<script lang="ts">
  /**
   * 목록 알림(§15 검수 반영) — 소리 없이 줄어든 목록이 없게 한다. 둘 다 없으면 아무것도 그리지 않는다.
   * - 형식 결함 행: 생산자 행을 그대로 넘기는 목록에서 계약에 맞지 않아 화면 가드가 뺀 행 — "형식 결함 행 〈n〉건 제외"와 사유 원문
   *   (목록 경로 · 기대 · 실제). 모델 전체를 거부하지 않는다.
   * - 잘린 목록: 서버가 응답 1MB 상한으로 자른 목록 — "전체 〈n〉 중 〈m〉 — 응답 상한으로 잘림".
   */
  import type { ListCut, RowDefect } from '../../data/briefing';

  let {
    defects,
    cuts = [],
    prefixes = null,
    pastTrimmed = null,
  }: {
    defects: readonly RowDefect[];
    cuts?: readonly ListCut[];
    prefixes?: readonly string[] | null;
    /** 달력 — 상한에 맞추려 오래된 쪽부터 뺀 지난 일정 수(서버 `rows_past_trimmed`, FIX-1021 B8). */
    pastTrimmed?: number | null;
  } = $props();

  const within = (list: string) => prefixes === null || prefixes.some((p) => list.startsWith(p));
  /** `prefixes` 가 있으면 그 목록 경로들로 시작하는 것만(한 모델을 여러 칸이 나눠 그릴 때). */
  const shown = $derived(defects.filter((d) => within(d.list)));
  const cut = $derived(cuts.filter((c) => within(c.list)));
</script>

{#each cut as c (c.list)}
  <p class="cut">전체 {c.total_count ?? '—'} 중 {c.shown} — 응답 상한(1MB)으로 잘림{#if pastTrimmed !== null && c.list === '$.data.rows'} · 지난 일정 {pastTrimmed}건을 오래된 쪽부터 뺌(다가올 일정은 전부){/if} <span class="mono">{c.list}</span></p>
{/each}
{#if shown.length}
  <details class="defects">
    <summary>형식 결함 행 {shown.length}건 제외</summary>
    <ul>
      {#each shown as d, i (i)}
        <li class="mono">{d.id ? `${d.id} — ` : ''}{d.reason}</li>
      {/each}
    </ul>
  </details>
{/if}

<style>
  .defects,
  .cut {
    font-size: var(--fs-12);
    color: var(--ink);
  }

  .cut .mono {
    color: var(--ink3);
  }

  summary {
    cursor: pointer;
  }

  ul {
    display: grid;
    gap: 2px;
    margin-top: 4px;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }
</style>
