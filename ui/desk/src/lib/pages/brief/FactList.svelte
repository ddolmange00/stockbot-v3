<script lang="ts">
  /**
   * 원문 추출 사실(§24) — 공시·기사 원문에서 생산자가 기계적으로 뽑은 금액·날짜·비율·주식 수·상대방. 값은 원문 표기 그대로이고
   * 줄마다 근거 위치(구획·블록·글자 범위)와 인용을 함께 보인다(접힘). 화면은 환산·계산·선별을 하지 않는다 — 서버 순서 그대로.
   */
  import type { FactLine } from './event';

  /** `total` = 서버가 앞 몇 건만 실었을 때의 전체 건수(목록 모델) — 나머지는 종목분석 공시·뉴스 탭에 전부. */
  let { facts, total = null }: { facts: FactLine[]; total?: number | null } = $props();
</script>

{#if facts.length}
  <details class="facts">
    <summary>원문 추출 사실 {total !== null && total > facts.length ? `${total}건 중 앞 ${facts.length}건` : `${facts.length}건`} — 근거 위치 동봉</summary>
    <ol>
      {#each facts as f (f.id)}
        <li>
          <span class="t">{f.text}</span>
          <span class="w">{f.where}</span>
          {#if f.quote}<span class="q">{f.quote}</span>{/if}
        </li>
      {/each}
    </ol>
  </details>
{/if}

<style>
  .facts summary {
    cursor: pointer;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  ol {
    margin: 6px 0 0;
    padding-left: 18px;
    display: grid;
    gap: 6px;
  }

  li {
    display: grid;
    gap: 1px;
    font-size: var(--fs-13);
  }

  .t {
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .w,
  .q {
    color: var(--ink3);
    font-size: var(--fs-12);
    overflow-wrap: anywhere;
  }
</style>
