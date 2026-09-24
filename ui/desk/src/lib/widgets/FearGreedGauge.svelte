<script lang="ts">
  /**
   * 공포·탐욕 반원 게이지 — 0(공포) ~ 100(탐욕) 척도 위에 생산자 점수 한 개를 표시한다(2026-09-24 대표님 "공포탐욕은 미장 국장 분리해서
   * … 나타내는 위젯 변경 필요"). 구간 이름(중립 등)은 생산자가 이 조회 모델에 싣지 않으므로 그리지 않는다 — 양 끝 척도 글자와 50 눈금만.
   * 점수가 없으면 호를 비우고 사유 원문을 보인다(0 이나 50 으로 채우지 않는다).
   */
  let { score, reason = null, dim = false }: { score: number | null; reason?: string | null; dim?: boolean } = $props();

  const R = 44;
  const CX = 56;
  const CY = 54;
  /** 0~100 → 반원 위 점(왼쪽 = 0, 오른쪽 = 100). */
  function point(v: number, r = R): [number, number] {
    const a = Math.PI * (1 - Math.min(100, Math.max(0, v)) / 100);
    return [CX + r * Math.cos(a), CY - r * Math.sin(a)];
  }
  const track = `M ${CX - R} ${CY} A ${R} ${R} 0 0 1 ${CX + R} ${CY}`;
  const fill = $derived.by(() => {
    if (score === null) return null;
    const [x, y] = point(score);
    return `M ${CX - R} ${CY} A ${R} ${R} 0 0 1 ${x.toFixed(2)} ${y.toFixed(2)}`;
  });
  const marker = $derived(score === null ? null : point(score));
  const [t50x1, t50y1] = point(50, R - 7);
  const [t50x2, t50y2] = point(50, R + 7);
</script>

<div class="gauge" class:dim>
  <svg viewBox="0 0 112 62" role="img" aria-label={score === null ? `공포·탐욕 점수 없음${reason ? ` — ${reason}` : ''}` : `공포·탐욕 ${score} / 100`}>
    <path d={track} class="track" />
    {#if fill}<path d={fill} class="fill" />{/if}
    <line x1={t50x1} y1={t50y1} x2={t50x2} y2={t50y2} class="tick" />
    {#if marker}<circle cx={marker[0]} cy={marker[1]} r="4.5" class="mark" />{/if}
  </svg>
  <span class="num tnum">{score === null ? '—' : score.toFixed(score % 1 === 0 ? 0 : 1)}</span>
  <span class="scale" aria-hidden="true"><span>공포</span><span>탐욕</span></span>
</div>

<style>
  /* 칸 폭에 맞춰 줄어든다(최대 112px) — 한 줄 호가판의 좁은 칸에서도 넘치지 않게. */
  .gauge {
    position: relative;
    display: grid;
    justify-items: center;
    width: 100%;
    max-width: 112px;
  }

  svg {
    display: block;
    width: 100%;
    height: auto;
    overflow: visible;
  }

  .track {
    fill: none;
    stroke: var(--line2);
    stroke-width: 6;
    stroke-linecap: round;
  }

  .fill {
    fill: none;
    stroke: var(--ink2);
    stroke-width: 6;
    stroke-linecap: round;
  }

  .tick {
    stroke: var(--ink3);
    stroke-width: 1;
  }

  .mark {
    fill: var(--ink);
    stroke: var(--bg);
    stroke-width: 2;
  }

  .num {
    position: absolute;
    top: 46%;
    font: 500 22px / 1 var(--f-mono);
    color: var(--ink);
  }

  .scale {
    display: flex;
    justify-content: space-between;
    width: 100%;
    margin-top: 2px;
    font-size: 11px;
    color: var(--ink3);
  }

  .dim .fill,
  .dim .num {
    opacity: 0.55;
  }
</style>
