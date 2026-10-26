<script lang="ts">
  /**
   * 폰 행 안 위치 트랙 — 가는 선 위 점 하나(비교군 안 백분위 · 범위 안 위치), 가운데 눈금 = 중앙값(10-27 폰 시안 ← Nerve 섹터 행).
   * 위치 · 색은 생산자 값을 그대로 옮긴다(화면이 새 판정을 만들지 않는다).
   */
  let {
    pos,
    tone = null,
    label,
    mid = true,
  }: {
    /** 0–100. */
    pos: number;
    /** 점 색 — 의미 색(유리 · 상승 = up, 불리 · 하락 = down), 뜻이 없으면 null. */
    tone?: 'up' | 'down' | null;
    /** 화면 낭독용(예: "섹터 안 백분위 74"). */
    label: string;
    /** 가운데 눈금(중앙값)을 그릴지. */
    mid?: boolean;
  } = $props();
  const left = $derived(Math.min(100, Math.max(0, pos)));
</script>

<span class="trk" role="img" aria-label={label}>
  {#if mid}<i class="md"></i>{/if}
  <i class="dt" class:up={tone === 'up'} class:down={tone === 'down'} style:left="{left}%"></i>
</span>

<style>
  .trk {
    position: relative;
    display: block;
    width: 100%;
    height: 4px;
    margin: 0 6px;
    border-radius: 2px;
    background: var(--s3);
  }

  .md {
    position: absolute;
    top: -4px;
    left: 50%;
    width: 2px;
    height: 12px;
    margin-left: -1px;
    border-radius: 1px;
    background: var(--line2);
  }

  .dt {
    position: absolute;
    top: -4px;
    width: 12px;
    height: 12px;
    margin-left: -6px;
    border-radius: 50%;
    background: var(--ink2);
    box-shadow: 0 0 0 2px var(--bg);
  }

  .dt.up {
    background: var(--up);
  }

  .dt.down {
    background: var(--down);
  }
</style>
