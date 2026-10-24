<script lang="ts">
  /**
   * 잘린 목록 한 줄(§15 · FIX-1025 E19) — 서버가 응답 1MB 상한으로 목록 뒤쪽을 자르면(`<키>_truncated` · `<키>_total_count`)
   * "〈목록〉 전체 n건 중 m건만 받음"을 보인다(소리 없이 줄지 않게). 목록 경로 같은 코드 글자는 보이지 않는다(FIX-1025 E13).
   * 수는 서버 값 그대로 — 화면이 세거나 짐작하지 않는다. 잘린 목록이 없으면 아무것도 그리지 않는다.
   */
  import type { ListCut } from '../data/guard';

  let {
    cuts,
    prefixes = null,
    labels = {},
    pastTrimmed = null,
  }: {
    cuts: readonly ListCut[];
    /** 이 경로들로 시작하는 목록만(한 모델을 여러 칸이 나눠 그릴 때). */
    prefixes?: readonly string[] | null;
    /** 목록 키(경로의 마지막 이름) → 화면 이름. 없으면 아래 기본 이름. */
    labels?: Readonly<Record<string, string>>;
    /** 달력 — 상한에 맞추려 오래된 쪽부터 뺀 지난 일정 수(서버 `rows_past_trimmed`, FIX-1021 B8). */
    pastTrimmed?: number | null;
  } = $props();

  /** 목록 키의 기본 화면 이름(서버 모델이 쓰는 키). */
  const WORD: Readonly<Record<string, string>> = {
    waiting: '대기 후보',
    observing: '관찰 후보',
    timeline: '후보 기록',
    rows: '목록',
    items: '항목',
    sectors: '섹터',
    sector_flows: '섹터 수급',
    candidates: '후보',
    fills: '체결',
    lots: '로트',
    alerts: '경보',
  };

  function name(list: string): string {
    const key = list.slice(list.lastIndexOf('.') + 1);
    return labels[key] ?? WORD[key] ?? '목록';
  }

  const shown = $derived(cuts.filter((c) => prefixes === null || prefixes.some((p) => c.list.startsWith(p))));
</script>

{#each shown as c, i (i)}
  <p class="cut">
    {name(c.list)} {c.total_count !== null ? `전체 ${c.total_count.toLocaleString('ko-KR')}건 중 ` : ''}{c.shown.toLocaleString('ko-KR')}건만 받음 — 응답 1MB 상한으로 뒤쪽이 잘림{#if pastTrimmed !== null && c.list === '$.data.rows'} · 지난 일정 {pastTrimmed}건을 오래된 쪽부터 뺌(다가올 일정은 전부){/if}
  </p>
{/each}

<style>
  .cut {
    font-size: var(--fs-12);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }
</style>
