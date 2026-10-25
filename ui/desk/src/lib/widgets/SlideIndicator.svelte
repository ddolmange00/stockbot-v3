<script lang="ts" module>
  type Geo = { x: number; y: number; w: number; h: number };
  /** 같은 탭 줄(`memory` 이름)의 마지막 자리 — 화면 이동으로 탭 줄이 새로 그려져도 옛 자리에서 새 자리로 미끄러진다(공유 기하). */
  const lastGeo = new Map<string, Geo>();
</script>

<script lang="ts">
  /**
   * 미끄러지는 선택 표시 — 데스크의 모든 탭 · 세그먼트가 같은 하나를 쓴다(2026-10-25 정민님 "탭 선택 표시 형식이 다르다").
   * `target`(고른 칸) 자리를 재서 그 자리로 Svelte `Spring` 이 옮긴다: 다시 눌러도 지금 자리 · 속도에서 이어지고(중단 가능), 살짝 넘쳤다 선다.
   * 모양 둘: `line` = 칸 아래 2px 잉크 밑줄(폭은 scaleX — 크기 속성을 움직이지 않는다), `pill` = 칸 뒤 밝은 면(같은 폭 칸 묶음 — 이동만).
   * 부모(칸 목록)는 position: relative 여야 하고 칸(target)의 offsetParent 가 그 부모여야 한다. 처음 그릴 때 · 줄이 바뀔 때(폰 줄바꿈) ·
   * 모션 줄이기면 바로 그 자리에 놓는다.
   */
  import { untrack } from 'svelte';
  import { Spring } from 'svelte/motion';
  import { reducedMotion, SPRING_INDICATOR } from '../shell/motion';

  let {
    target,
    variant = 'line',
    memory = null,
  }: {
    target: HTMLElement | null;
    variant?: 'line' | 'pill';
    /** 탭 줄 이름 — 주면 그 줄이 다시 그려질 때 마지막 자리에서 출발한다. */
    memory?: string | null;
  } = $props();

  const geo = new Spring({ x: 0, y: 0, w: 0, h: 0 }, SPRING_INDICATOR);
  let shown = $state(false);
  let el = $state<HTMLSpanElement | null>(null);

  function measure(instant: boolean) {
    const t = target;
    if (!t || !t.isConnected || t.offsetParent === null) {
      shown = false;
      return;
    }
    const next = { x: t.offsetLeft, y: t.offsetTop, w: t.offsetWidth, h: t.offsetHeight };
    if (!next.w || !next.h) return;
    const reduce = reducedMotion();
    // 처음 그릴 때 — 같은 줄의 마지막 자리가 있으면(화면 이동으로 다시 그려짐) 거기서 출발해 미끄러진다.
    const prev = !shown && memory ? lastGeo.get(memory) : undefined;
    if (prev && !instant && !reduce && Math.abs(prev.y - next.y) <= 1 && (prev.x !== next.x || prev.w !== next.w)) {
      void geo.set(prev, { instant: true });
      void geo.set(next);
    } else {
      const rowChange = Math.abs(next.y - geo.target.y) > 1;
      void geo.set(next, instant || !shown || rowChange || reduce ? { instant: true } : undefined);
    }
    if (memory) lastGeo.set(memory, next);
    shown = true;
  }

  $effect(() => {
    void target;
    untrack(() => measure(false));
  });

  // 칸 폭이 바뀌면(글꼴 도착 · 창 크기 · 칸 글자 수) 다시 잰다 — 이때는 미끄러지지 않고 바로.
  $effect(() => {
    const host = el?.parentElement;
    const t = target;
    if (!host) return;
    const ro = new ResizeObserver(() => untrack(() => measure(true)));
    ro.observe(host);
    if (t) ro.observe(t);
    return () => ro.disconnect();
  });

  const transform = $derived(
    variant === 'line'
      ? `translate3d(${geo.current.x}px, ${geo.current.y + geo.current.h - 2}px, 0) scaleX(${geo.current.w / 100})`
      : `translate3d(${geo.current.x}px, ${geo.target.y}px, 0)`,
  );
</script>

<span
  bind:this={el}
  class="ind {variant}"
  aria-hidden="true"
  style:opacity={shown ? 1 : 0}
  style:transform
  style:width={variant === 'pill' ? `${geo.target.w}px` : null}
  style:height={variant === 'pill' ? `${geo.target.h}px` : null}
></span>

<style>
  .ind {
    position: absolute;
    left: 0;
    top: 0;
    pointer-events: none;
    transform-origin: 0 0;
    transition: opacity var(--dur-pop) var(--ease-out);
  }

  /* 밑줄 = 100px 막대를 칸 폭만큼 scaleX(색 면이라 늘려도 모양이 그대로). */
  .line {
    width: 100px;
    height: 2px;
    background: var(--ink);
    z-index: 1;
  }

  /* 면 = 고른 칸 뒤 밝은 면(칸 글자 아래). */
  .pill {
    border-radius: var(--r-chip);
    background: var(--s1);
    box-shadow: 0 0 0 1px var(--line);
    z-index: 0;
  }
</style>
