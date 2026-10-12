<script lang="ts">
  /**
   * 시스템 · 계약 공백 — 개발 목록(정민님 2026-10-13 04:1x). 질문: "백엔드가 아직 만들지 않아 화면에서 숨긴 값은 무엇이고 어디인가?"
   * 메인 화면은 생산자 없는 칸을 그리지 않고 여기에만 등록한다(`shell/gaps.svelte.ts`). 이 세션에서 연 화면 기준 — 값이 생기면 그 화면은
   * 값을 그리고 등록하지 않는다. 겹침: 데이터 탭(원천 건강)·로그 탭과 다르다 — 원천은 있으나 값이 낡은 것은 거기, 원천이 없는 칸은 여기.
   */
  import { contractGaps } from '../../shell/gaps.svelte';
  import Section from '../auto/Section.svelte';

  const rows = $derived(contractGaps.list);
</script>

<Section id="sys-gaps" title="계약 공백" meta={{ tone: 'muted', text: `이 세션에서 연 화면 기준 ${rows.length}칸` }}>
  {#if rows.length === 0}
    <p class="blank">이 세션에서 연 화면에 생산자 없는 칸이 없었음 — 다른 화면을 열면 그 화면의 공백이 여기 모인다</p>
  {:else}
    <table>
      <thead><tr><th scope="col">화면</th><th scope="col">칸</th><th scope="col">값을 낼 작업·사유</th></tr></thead>
      <tbody>
        {#each rows as g (g.where + g.field + g.reason)}
          <tr><td class="mono">{g.where}</td><td>{g.field}</td><td>{g.reason}</td></tr>
        {/each}
      </tbody>
    </table>
  {/if}
</Section>

<style>
  .blank {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-13);
  }

  th {
    padding: 6px 10px 6px 0;
    text-align: left;
    font-weight: 500;
    color: var(--ink3);
    border-bottom: 1px solid var(--line);
  }

  td {
    padding: 8px 10px 8px 0;
    vertical-align: top;
    border-bottom: 1px solid var(--line);
    overflow-wrap: anywhere;
  }

  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-12);
    color: var(--ink2);
  }
</style>
