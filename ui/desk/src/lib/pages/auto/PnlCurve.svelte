<script lang="ts">
  /**
   * 계좌 곡선(자동매매 › 수익) — 서버 `curve.day · week · month` 점 그대로, [일 | 주 | 월] 은 그릴 목록만 바꾼다(정민님 10-27 "차트는 하나로
   * 두고 버튼 누르면 보여주는축을 바꿔주는거지"). 빈 점은 선을 끊고 점선으로 잇고, 오늘(진행 중)은 빈 점, 복원한 마감은 네모 점. 점선
   * 가로줄 = 개설 금액(곡선 시작값). 선은 처음 그릴 때 한 번 그어진다(transform/opacity 대신 획 길이 — `prefers-reduced-motion` 이면 바로).
   * 폭 = 구획의 실제 폭(폰 폭 이하는 360 기준).
   */
  import { curvePoints, PNL_SCALES, type PnlData, type PnlScale } from '../../data/runtimePnl';
  import { tip } from '../../shell/tooltip.svelte';
  import { moneyOf } from './pnlView';

  let { d, height = null }: { d: PnlData; height?: number | null } = $props();

  let scale = $state<PnlScale>('day');
  const SCALE_LABEL: Record<PnlScale, string> = { day: '일', week: '주', month: '월' };
  const money = $derived(moneyOf(d.currency));
  const pts = $derived(curvePoints(d, scale));

  let chartW = $state(360);
  const W = $derived(Math.max(360, Math.round(chartW)));
  const H = $derived(height ?? (W > 600 ? 260 : 180));
  const PAD = { l: 8, r: 8, t: 24, b: 22 };
  const geo = $derived.by(() => {
    const vals = pts.map((p) => p.value).filter((v): v is number => v !== null);
    if (vals.length === 0) return null;
    let lo = Math.min(...vals);
    let hi = Math.max(...vals);
    if (hi === lo) {
      hi += Math.abs(hi) * 0.001 || 1;
      lo -= Math.abs(lo) * 0.001 || 1;
    }
    const n = Math.max(pts.length - 1, 1);
    const x = (i: number) => PAD.l + ((W - PAD.l - PAD.r) * i) / n;
    const y = (v: number) => PAD.t + ((H - PAD.t - PAD.b) * (hi - v)) / (hi - lo);
    const known = pts.map((p, i) => (p.value === null ? null : { x: x(i), y: y(p.value), p }));
    const solid: string[] = [];
    const gaps: string[] = [];
    let prev: { x: number; y: number } | null = null;
    let broke = false;
    for (const k of known) {
      if (!k) {
        if (prev) broke = true;
        continue;
      }
      if (prev) (broke ? gaps : solid).push(`M${prev.x.toFixed(1)} ${prev.y.toFixed(1)}L${k.x.toFixed(1)} ${k.y.toFixed(1)}`);
      prev = k;
      broke = false;
    }
    const base = d.curve.start.value === null ? null : Number(d.curve.start.value);
    const lastKnown = [...known].reverse().find((k) => k !== null) ?? null;
    return {
      known,
      solid: solid.join(''),
      gaps: gaps.join(''),
      baseY: base === null || !Number.isFinite(base) ? null : y(base),
      first: pts[0]?.label ?? '',
      last: pts.at(-1)?.label ?? '',
      lastKnown,
    };
  });
  const lastTone = $derived.by(() => {
    const first = pts.find((p) => p.value !== null)?.value ?? null;
    const last = [...pts].reverse().find((p) => p.value !== null)?.value ?? null;
    return first === null || last === null || last === first ? 'flat' : last > first ? 'up' : 'down';
  });
  const restoredPts = $derived(pts.filter((p) => p.restored).length);
  const legend = $derived(
    [
      pts.some((p) => p.value === null) ? `점선 = 마감 기록 없는 구간 ${pts.filter((p) => p.value === null).length}${scale === 'day' ? '일' : '점'}` : null,
      pts.at(-1)?.provisional ? '빈 점 = 오늘(진행 중)' : null,
      restoredPts ? `네모 점 = 복원한 마감${scale === 'day' ? ` ${restoredPts}일` : ''}` : null,
    ].filter((x): x is string => x !== null),
  );
  const firstClause = (s: string | null) => (s ? s.split(' — ')[0] : '');
  /** 그린 점의 수 — 단위를 바꾸면 선을 다시 긋는다(키). */
  const drawKey = $derived(`${scale}|${pts.length}`);
</script>

<div class="curve" bind:clientWidth={chartW}>
  <div class="seg" role="group" aria-label="곡선 단위">
    {#each PNL_SCALES as s (s)}
      <button type="button" class="sb press" aria-pressed={scale === s} onclick={() => (scale = s)}>{SCALE_LABEL[s]}</button>
    {/each}
  </div>
  {#if geo}
    <svg viewBox="0 0 {W} {H}" role="img" aria-label="계좌 총평가 {SCALE_LABEL[scale]} 단위 — {pts.length}점, 기록 없는 점 {pts.filter((p) => p.value === null).length}">
      {#if geo.baseY !== null}
        <line class="base" x1={PAD.l} x2={W - PAD.r} y1={geo.baseY} y2={geo.baseY} />
        <text class="ax" x={PAD.l} y={geo.baseY - 4}>개설 {money(d.curve.start.value)}</text>
      {/if}
      {#if geo.gaps}<path class="gap" d={geo.gaps} />{/if}
      {#key drawKey}
        {#if geo.solid}<path class="ln {lastTone}" d={geo.solid} pathLength="1" />{/if}
      {/key}
      {#each geo.known as k, i (i)}
        {#if k?.p.restored}
          <rect class="pt {lastTone}" x={k.x - 3} y={k.y - 3} width="6" height="6" />
        {:else if k}
          <circle class="pt {lastTone}" class:prov={k.p.provisional} cx={k.x} cy={k.y} r={k.p.provisional ? 4 : 3} />
        {/if}
      {/each}
      {#if geo.lastKnown}
        <text class="lv tnum" x={Math.min(geo.lastKnown.x, W - PAD.r)} y={Math.max(12, geo.lastKnown.y - 10)} text-anchor="end">{money(String(geo.lastKnown.p.value))}</text>
      {/if}
      <text class="ax" x={PAD.l} y={H - 4}>{geo.first}</text>
      <text class="ax" x={W - PAD.r} y={H - 4} text-anchor="end">{pts.at(-1)?.provisional ? '지금' : geo.last}</text>
    </svg>
    {#if legend.length}
      <p
        class="note"
        use:tip={[
          pts.some((p) => p.value === null) ? `기록 없음: ${pts.filter((p) => p.value === null).map((p) => p.label).join(' · ')}` : null,
          restoredPts ? `복원: ${pts.filter((p) => p.restored).map((p) => p.label).join(' · ')}` : null,
        ]
          .filter(Boolean)
          .join('\n') || null}
      >
        {legend.join(' · ')}
      </p>
    {/if}
  {:else}
    <p class="why">곡선에 그릴 점이 아직 없음</p>
  {/if}
  <p class="note" use:tip={d.basis_text}>{firstClause(d.basis_text) || d.basis}</p>
</div>

<style>
  .curve {
    display: grid;
    gap: 8px;
    min-width: 0;
  }

  .seg {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    justify-self: start;
    width: min(240px, 100%);
    padding: 3px;
    border-radius: var(--r-ctl, 8px);
    background: var(--s2);
  }

  .sb {
    min-height: 32px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--ink2);
    font: inherit;
    font-size: var(--fs-14, 14px);
    cursor: pointer;
  }

  .sb[aria-pressed='true'] {
    background: var(--bg);
    color: var(--ink);
    font-weight: 600;
  }

  svg {
    width: 100%;
    height: auto;
    overflow: visible;
  }

  .base {
    stroke: var(--line2);
    stroke-dasharray: 3 4;
  }

  .gap {
    fill: none;
    stroke: var(--line2);
    stroke-width: 1.5;
    stroke-dasharray: 2 5;
  }

  /* 선 긋기: 획 길이를 1 로 재(pathLength) 0 → 1. 대시는 그리는 동안의 keyframes 안에만 — 끝 상태(기본 규칙)는 대시 없는 온전한 선이다.
     기본 규칙에 dasharray 를 두면 Edge 가 끊긴 구간(M 이 여럿인 선)마다 대시를 새로 시작해 점마다 짧은 조각만 그렸다(11-01 화면 검수). */
  .ln {
    fill: none;
    stroke: var(--ink2);
    stroke-width: 2;
    animation: draw 1.2s cubic-bezier(0.22, 1, 0.36, 1) backwards;
  }

  @keyframes draw {
    from {
      stroke-dasharray: 1;
      stroke-dashoffset: 1;
    }

    to {
      stroke-dasharray: 1;
      stroke-dashoffset: 0;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .ln {
      animation: none;
    }
  }

  .ln.up,
  .pt.up {
    stroke: var(--up);
  }

  .ln.down,
  .pt.down {
    stroke: var(--down);
  }

  .pt {
    fill: var(--ink2);
    stroke: var(--ink2);
  }

  .pt.up {
    fill: var(--up);
  }

  .pt.down {
    fill: var(--down);
  }

  .pt.prov {
    fill: var(--bg);
    stroke-width: 2;
  }

  .ax {
    font-size: 12px;
    fill: var(--ink3);
  }

  .lv {
    font-size: 13px;
    fill: var(--ink);
  }

  .note,
  .why {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .why {
    color: var(--ink2);
  }
</style>
