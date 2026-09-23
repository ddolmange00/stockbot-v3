<script lang="ts">
  /**
   * 타일 격자 골격(§4.6 "타일 = 타일 격자") — 타일 하나 = 이름 · 값 · 등락·as-of · 스파크라인 자리. 높이 = --tile-h.
   * 열 수는 칸 폭으로 정한다(2 · 3 · 4 · 6열) — 타일 12개가 6열이면 두 줄로 딱 맞는다.
   */
  import Skeleton from '../state/Skeleton.svelte';

  let { count }: { count: number } = $props();

  const slots = $derived(Array.from({ length: count }, (_, i) => i));
</script>

<div class="wrap">
  <ul class="tiles" aria-hidden="true">
    {#each slots as i (i)}
      <li class="tile">
        <Skeleton width="52%" height="12px" />
        <Skeleton width="70%" height="18px" />
        <Skeleton width="42%" height="12px" />
        <Skeleton width="100%" height="22px" />
      </li>
    {/each}
  </ul>
</div>

<style>
  .wrap {
    container-type: inline-size;
  }

  .tiles {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 8px;
  }

  @container (min-width: 480px) {
    .tiles {
      grid-template-columns: repeat(3, minmax(0, 1fr));
    }
  }

  @container (min-width: 720px) {
    .tiles {
      grid-template-columns: repeat(4, minmax(0, 1fr));
    }
  }

  @container (min-width: 960px) {
    .tiles {
      grid-template-columns: repeat(6, minmax(0, 1fr));
    }
  }

  .tile {
    height: var(--tile-h);
    display: grid;
    grid-template-rows: 16px 22px 16px minmax(0, 1fr);
    align-items: center;
    gap: 4px;
    padding: 10px 12px;
    border: 1px solid var(--line);
    border-radius: var(--r-panel);
    background: var(--bg);
  }
</style>
