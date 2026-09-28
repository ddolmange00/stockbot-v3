<script lang="ts">
  /**
   * 가로 막대 목록 골격(§4.6 "차트 = 축 틀") — 행 = 이름 · 막대 자리 · 값. 행 높이 = --bar-row-h.
   * 막대 길이는 모두 같게 둔다(골격이 데이터처럼 읽히지 않게). 묶음이 둘이면 칸이 넓을 때 나란히, 좁으면 위아래.
   */
  import LoadingNote from '../state/LoadingNote.svelte';
  import Skeleton from '../state/Skeleton.svelte';

  let { groups, label = null, since = null }: { groups: { label: string; rows: number }[]; label?: string | null; since?: number | null } = $props();
</script>

<div class="skw">
  <LoadingNote {label} {since} overlay />
<div class="wrap" aria-hidden="true">
  <div class="groups" class:pair={groups.length > 1}>
    {#each groups as g (g.label)}
      <div class="group">
        <p class="gl">{g.label}</p>
        <ul>
          {#each Array.from({ length: g.rows }, (_, i) => i) as i (i)}
            <li class="bar-row">
              <Skeleton width="100%" height="10px" />
              <span class="track"></span>
              <Skeleton width="100%" height="10px" />
            </li>
          {/each}
        </ul>
      </div>
    {/each}
  </div>
</div>
</div>

<style>
  .skw {
    position: relative;
    min-width: 0;
  }

  .wrap {
    container-type: inline-size;
  }

  .groups {
    display: grid;
    gap: 12px;
  }

  @container (min-width: 420px) {
    .groups.pair {
      grid-template-columns: repeat(2, minmax(0, 1fr));
      align-items: start;
    }
  }

  .gl {
    height: 18px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  ul {
    display: grid;
    gap: 2px;
  }

  .bar-row {
    display: grid;
    grid-template-columns: 76px minmax(0, 1fr) 44px;
    align-items: center;
    gap: 8px;
    height: var(--bar-row-h);
  }

  .track {
    height: 8px;
    border-radius: 2px;
    background: var(--s2);
  }
</style>
