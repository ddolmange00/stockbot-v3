<script lang="ts">
  /**
   * 러너 섹터 단면(세대 17) — 러너 등급(§3-3)이 읽는 단면 그대로. 머리 줄 = 기준 세션·계산 시각·크기(만들지 못했으면 러너의 이유),
   * 펼침 = 순위 섹터(서버 값). 화면은 순위·띠를 새로 만들지 않는다.
   */
  import type { RsRunner } from '../../data/atlas';
  import { bandText, rsText, sectionHead } from './runnerView';

  let { block }: { block: RsRunner } = $props();
</script>

<div class="runner-rs">
  <p class="head">{sectionHead(block)}</p>
  {#if block.status === 'READY' && block.section === 'BUILT'}
    {#if block.sectors.length}
      <details>
        <summary>순위 섹터 {block.sectors.length}개</summary>
        <table>
          <thead><tr><th>순위</th><th>섹터</th><th>RS</th><th>백분위</th><th>띠</th><th>구성</th></tr></thead>
          <tbody>
            {#each block.sectors as r (r.sector)}
              <tr>
                <td class="tnum">{r.rank}</td>
                <td>{r.sector}</td>
                <td class="tnum">{rsText(r.rs_pct)}</td>
                <td class="tnum">{r.pctile === null ? '—' : r.pctile.toFixed(0)}</td>
                <td>{bandText(r)}</td>
                <td class="tnum">{r.member_count}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </details>
    {:else}
      <p class="dim">순위에 오른 섹터 없음</p>
    {/if}
  {/if}
  <p class="note">{block.text}</p>
</div>

<style>
  .runner-rs {
    margin: 2px 0 6px;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .runner-rs p {
    margin: 0 0 2px;
  }

  .note,
  .dim {
    color: var(--ink3);
  }

  table {
    border-collapse: collapse;
    margin: 4px 0;
  }

  th,
  td {
    padding: 1px 10px 1px 0;
    text-align: left;
    font-weight: normal;
  }

  th {
    color: var(--ink3);
  }

  summary {
    cursor: pointer;
    color: var(--ink2);
  }
</style>
