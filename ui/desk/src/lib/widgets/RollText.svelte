<script lang="ts">
  /**
   * 바뀐 자리만 굴러가는 숫자(2026-10-07 대표님 "모션" — 모션 규격 보드의 "숫자 굴림 320ms").
   * 글자를 칸으로 나눠, 이전 값과 같은 자리는 그대로 두고 바뀐 자리만 위(오름)·아래(내림)에서 밀려 들어온다.
   * 첫 값·글자 수가 바뀐 경우는 굴리지 않는다(자리 맞춤이 의미 없을 때). 값 자체는 서버 글자 그대로 — 포맷은 호출 쪽.
   * 모션 줄이기(OS·데스크 설정)면 그냥 바뀐다. 화면 낭독기는 완성 글자만 읽는다.
   */
  let {
    text,
    dir = 0,
    flash = false,
  }: {
    text: string;
    /** 1 = 올라감(위에서), -1 = 내려감(아래에서), 0 = 방향 모름(위에서). */
    dir?: number;
    /** 바뀐 자리만 오름 빨강 · 내림 파랑으로 물들였다 --dur-flash 동안 빠짐(가격 변화 — 명세 "가격이 바뀐다", 토스증권 현재가). */
    flash?: boolean;
  } = $props();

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
  {#each rolled as c (c.key)}<span class="d" class:in={c.changed} class:down={dir < 0} class:tint={flash && c.changed && dir !== 0} aria-hidden="true">{c.ch}</span>{/each}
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

  .d.in.tint {
    animation:
      roll-up 320ms var(--ease),
      tint-up var(--dur-flash) var(--ease);
  }

  .d.in.down.tint {
    animation:
      roll-down 320ms var(--ease),
      tint-down var(--dur-flash) var(--ease);
  }

  @keyframes tint-up {
    from {
      color: var(--up);
    }
  }

  @keyframes tint-down {
    from {
      color: var(--down);
    }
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
    .d.in,
    .d.in.tint,
    .d.in.down.tint {
      animation: none;
    }
  }

  :global(:root[data-motion='reduce']) .d.in,
  :global(:root[data-motion='reduce']) .d.in.tint,
  :global(:root[data-motion='reduce']) .d.in.down.tint {
    animation: none;
  }
</style>
