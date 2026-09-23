<script lang="ts">
  /**
   * 로딩 — 최종 배치와 같은 치수의 골격, 한 번 쓸기(§4.6).
   * 400ms 안에 데이터가 오면 보이지 않는다(자리만 차지해 레이아웃이 뛰지 않음).
   */
  let {
    width = '100%',
    height = '1em',
    radius = 'var(--r-chip)',
  }: { width?: string; height?: string; radius?: string } = $props();
</script>

<span class="sk" style:width style:height style:border-radius={radius} aria-hidden="true"></span>

<style>
  .sk {
    display: inline-block;
    vertical-align: middle;
    background: linear-gradient(100deg, var(--s2) 30%, var(--s3) 50%, var(--s2) 70%);
    background-size: 220% 100%;
    background-position: 120% 0;
    opacity: 0;
    animation:
      sk-show 1ms linear 400ms forwards,
      sk-sweep 1.2s var(--ease) 400ms 1 forwards;
  }

  @keyframes sk-show {
    to {
      opacity: 1;
    }
  }

  @keyframes sk-sweep {
    from {
      background-position: 120% 0;
    }
    to {
      background-position: -20% 0;
    }
  }
</style>
