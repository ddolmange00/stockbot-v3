<script lang="ts">
  /**
   * 바뀐 자리만 굴러가는 숫자(2026-10-07 대표님 "모션" — 모션 규격 보드의 "숫자 굴림 320ms").
   * 글자를 칸으로 나눠, 이전 값과 같은 자리는 그대로 두고 바뀐 자리만 위(오름)·아래(내림)에서 밀려 들어온다.
   * 첫 값·글자 수가 바뀐 경우는 굴리지 않는다(자리 맞춤이 의미 없을 때). 값 자체는 서버 글자 그대로 — 포맷은 호출 쪽.
   * 모션 줄이기(OS·데스크 설정)면 그냥 바뀐다. 화면 낭독기는 완성 글자만 읽는다.
   */
  let { text, dir = 0 }: { text: string; /** 1 = 올라감(위에서), -1 = 내려감(아래에서), 0 = 방향 모름(위에서). */ dir?: number } = $props();

  let prev = '';
  let rolled = $state<{ ch: string; changed: boolean; key: number }[]>([]);
  let seq = 0;

  $effect(() => {
    const next = text;
    const sameShape = prev.length === next.length && prev !== '';
    seq += 1;
    rolled = [...next].map((ch, i) => ({ ch, changed: sameShape && prev[i] !== ch && /\d/.test(ch), key: sameShape && prev[i] !== ch ? seq * 1000 + i : i }));
    prev = next;
  });
</script>

<span class="roll" aria-label={text}>
  {#each rolled as c (c.key)}<span class="d" class:in={c.changed} class:down={dir < 0} aria-hidden="true">{c.ch}</span>{/each}
</span>

<style>
  .roll {
    display: inline-flex;
    overflow: hidden;
    vertical-align: bottom;
  }

  .d {
    display: inline-block;
  }

  .d.in {
    animation: roll-up 320ms var(--ease);
  }

  .d.in.down {
    animation-name: roll-down;
  }

  @keyframes roll-up {
    from {
      transform: translateY(70%);
    }
  }

  @keyframes roll-down {
    from {
      transform: translateY(-70%);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .d.in {
      animation: none;
    }
  }

  :global(:root[data-motion='reduce']) .d.in {
    animation: none;
  }
</style>
