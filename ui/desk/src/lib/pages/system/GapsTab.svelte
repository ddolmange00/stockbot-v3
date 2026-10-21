<script lang="ts">
  /**
   * 시스템 · 계약 공백 — 개발 목록(정민님 2026-10-13 04:1x) · TERDIEN 시안 SysGaps(10-19). 질문: "백엔드가 아직 만들지 않아 화면에서 숨긴 값은 무엇이고 어디인가?"
   * 메인 화면은 생산자 없는 칸을 그리지 않고 여기에만 등록한다(`shell/gaps.svelte.ts`). 이 세션에서 연 화면 기준 — 값이 생기면 그 화면은
   * 값을 그리고 등록하지 않는다. 시안의 작업·상태·열린 날 열은 작업원장 조회 계약이 없어 그리지 않는다.
   */
  import { PAGES } from '../../nav';
  import { contractGaps } from '../../shell/gaps.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';

  const rows = $derived(contractGaps.list);
  const pageOf = (where: string) => where.split(/[/ ]/)[0];
  const pageName = (id: string) => PAGES.find((p) => p.id === id)?.label ?? id;
  const byPage = $derived.by(() => {
    const m = new Map<string, number>();
    for (const g of rows) m.set(pageOf(g.where), (m.get(pageOf(g.where)) ?? 0) + 1);
    return [...m.entries()].sort((a, b) => b[1] - a[1]);
  });
  const hm = (ms: number) => new Date(ms).toLocaleTimeString('ko-KR', { hour12: false });
</script>

<ContractGap field="시스템 › 계약 공백 › 작업 · 상태 · 열린 날" reason="작업원장(control/tasks) 조회 계약 없음 — 이 목록은 이 세션에서 화면이 등록한 것만" />

<p class="sum">
  <span class="dot {rows.length ? 'warn' : 'ok'}" aria-hidden="true"></span>
  <span>계약 공백 <b class="m">{rows.length}</b></span>
  <span class="part">화면 <b class="m">{new Set(rows.map((g) => g.where)).size}</b> · 이 세션에서 연 화면 기준</span>
</p>

{#if byPage.length}
  <div class="strip" aria-label="페이지별 공백">
    {#each byPage as [p, n] (p)}<div><span class="k">{pageName(p)}</span><span class="v m">{n}</span></div>{/each}
  </div>
{/if}

<section class="sec" aria-label="공백 목록">
  <h2 class="sh">공백 목록</h2>
  {#if rows.length === 0}
    <p class="blank">이 세션에서 연 화면에 생산자 없는 칸 없음</p>
  {:else}
    <div class="tw">
      <table class="t m-stack">
        <thead><tr><th scope="col">페이지</th><th scope="col">화면</th><th scope="col">칸</th><th scope="col">값을 낼 작업·사유</th><th scope="col" class="r">처음 본 시각</th></tr></thead>
        <tbody>
          {#each rows as g (g.where + g.field + g.reason)}
            <tr><td>{pageName(pageOf(g.where))}</td><td class="m i2">{g.where}</td><td class="wrap m-lead">{g.field}</td><td class="wrap i2">{g.reason}</td><td class="r m">{hm(g.seen_at)}</td></tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

<style>
  .strip {
    display: flex;
    flex-wrap: wrap;
    gap: 0 28px;
    padding: 12px 0 4px;
    border-bottom: 1px solid var(--line);
  }
  .strip div {
    display: grid;
    gap: 2px;
    padding-bottom: 8px;
  }
  .k {
    font-size: 12px;
    color: var(--ink3);
  }
  .v {
    font-size: 18px;
    font-weight: 600;
  }
</style>
