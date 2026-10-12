<script lang="ts">
  /**
   * 자산 곡선(P2, 세대 20 `nav_history`) — 서버 세션 마감 NAV 점 그대로. 실선 = 입출금 보정 원가 기준 장부(`flow_adjusted`,
   * 자산 곡선), 점선 = 평가 NAV(`valuation_nav`, 값이 있는 세션만). 점이 없는 세션(러너가 마감~개장 사이에 돌지 않음 —
   * `sessions` 에는 있음)은 선을 끊는다: 이어 그리면 그 사이 값을 지어내는 셈이다. 낙폭은 서버 `drawdown` 값을 그대로 쓴다.
   * 화면은 값·판정을 만들지 않는다(축 눈금은 보이는 점의 최소·최대).
   */
  import type { NavHistory, NavPoint } from '../../data/runtime';
  import { bpText } from '../../data/valuation';
  import { decimalText, moneyText } from './view';
  import { reasonText } from '../../blank';

  let {
    nav,
    sessionDates = [],
    currency = null,
  }: {
    nav: NavHistory | null;
    /** `sessions` 표에 있는 세션 날짜 — 점이 없는 세션을 끊어 그리는 데만 쓴다. */
    sessionDates?: readonly string[];
    currency?: string | null;
  } = $props();

  const W = 600;
  const H = 140;
  const PAD = { l: 8, r: 8, t: 10, b: 18 };

  const byDate = $derived(new Map((nav?.points ?? []).map((p) => [p.session_date, p])));
  /** x 축 = NAV 점 세션 ∪ 장부 세션(점 없는 세션 = 빈칸). */
  const days = $derived([...new Set([...(nav?.points ?? []).map((p) => p.session_date), ...sessionDates])].sort());
  const missing = $derived(days.filter((d) => !byDate.has(d)));
  const num = (v: string | null) => (v === null ? null : Number(v));
  const values = $derived(
    (nav?.points ?? []).flatMap((p) => [num(p.flow_adjusted), num(p.valuation_nav)]).filter((v): v is number => v !== null && Number.isFinite(v)),
  );
  const lo = $derived(values.length ? Math.min(...values) : 0);
  const hi = $derived(values.length ? Math.max(...values) : 1);
  const x = (i: number) => PAD.l + (days.length > 1 ? (i / (days.length - 1)) * (W - PAD.l - PAD.r) : (W - PAD.l - PAD.r) / 2);
  const y = (v: number) => (hi === lo ? H / 2 : PAD.t + (1 - (v - lo) / (hi - lo)) * (H - PAD.t - PAD.b));

  /** 이어진 구간만 잇는 경로 — 값이 없는 세션에서 끊는다. */
  function path(pick: (p: NavPoint) => string | null): string {
    let d = '';
    let open = false;
    days.forEach((day, i) => {
      const p = byDate.get(day);
      const v = p ? num(pick(p)) : null;
      if (v === null || !Number.isFinite(v)) {
        open = false;
        return;
      }
      d += `${open ? 'L' : 'M'}${x(i).toFixed(1)},${y(v).toFixed(1)}`;
      open = true;
    });
    return d;
  }

  const money = (v: string | null) => (v === null ? '—' : moneyText(v, currency));
  const allOpening = $derived((nav?.points ?? []).length > 0 && (nav?.points ?? []).every((p) => p.flow_basis === 'OPENING_IMMUTABLE'));
  const last = $derived(nav?.points.at(-1) ?? null);
</script>

{#if nav === null}
  <p class="dim">자산 곡선 — 이 서버 판본이 세션 마감 NAV 를 싣지 않음</p>
{:else if nav.points.length === 0}
  <p class="dim">자산 곡선 — {nav.blank_reason ?? '세션 마감 NAV 점 없음'}</p>
{:else}
  <figure class="nav">
    <svg viewBox="0 0 {W} {H}" role="img" aria-label="세션 마감 자산 곡선 {nav.points.length}점">
      <line class="base" x1={PAD.l} x2={W - PAD.r} y1={H - PAD.b} y2={H - PAD.b} />
      {#each missing as d (d)}
        {@const i = days.indexOf(d)}
        <line class="gap" x1={x(i)} x2={x(i)} y1={PAD.t} y2={H - PAD.b} />
      {/each}
      <path class="book" d={path((p) => p.flow_adjusted)} />
      <path class="val" d={path((p) => p.valuation_nav)} />
      {#each days as d, i (d)}
        {@const p = byDate.get(d)}
        {#if p && num(p.flow_adjusted) !== null}
          <circle class="pt" cx={x(i)} cy={y(num(p.flow_adjusted) ?? 0)} r="3"><title>{`${d} · 원가 기준(입출금 보정) ${money(p.flow_adjusted)} · 평가 NAV ${p.valuation_nav !== null ? money(p.valuation_nav) : `없음 — ${p.valuation_blank_reason ?? '사유 없음'}`}`}</title></circle>
        {/if}
      {/each}
      <text class="ax" x={PAD.l} y={H - 4}>{days[0]}</text>
      <text class="ax end" x={W - PAD.r} y={H - 4}>{days.at(-1)}</text>
    </svg>
    <figcaption class="leg">
      <span><i class="k book"></i>원가 기준 장부(입출금 보정)</span>
      <span><i class="k val"></i>평가 NAV(값 있는 세션만)</span>
      <span class="tnum">범위 {decimalText(String(lo))} ~ {decimalText(String(hi))}</span>
    </figcaption>
  </figure>
  <p class="sub tnum">
    마지막 {last?.session_date ?? '—'} · 원가 기준 {money(last?.flow_adjusted ?? null)} · 평가 NAV {last?.valuation_nav !== null && last?.valuation_nav !== undefined ? money(last.valuation_nav) : '—'}{#if nav.truncated} · {nav.points.length}/{nav.total_count}점{:else} · {nav.points.length}점{/if}{#if allOpening} · 입출금 없음(시작 자본 고정){/if}
  </p>
  {#if last && last.valuation_nav === null}<p class="dim">평가 NAV 없음 — {reasonText(last.valuation_blank_reason)}</p>{/if}
  {#each [['원가 기준', nav.drawdown], ['평가 NAV', nav.valuation_drawdown]] as const as [label, dd] (label)}
    {#if dd}
      <p class="sub tnum">
        최대 낙폭({label}) {dd.max_drawdown !== null ? `${money(dd.max_drawdown)}${dd.max_drawdown_bp !== null ? ` · ${bpText(-dd.max_drawdown_bp)}` : ''}` : '—'}{#if dd.peak_session} · 고점 {dd.peak_session} → 저점 {dd.trough_session ?? '—'}{/if}{#if dd.blank_reason} — {dd.blank_reason}{/if}
      </p>
    {/if}
  {/each}
  {#if missing.length && nav.not_recorded_rule}<p class="dim">점 없는 세션 {missing.length}개(세로 점선) — {nav.not_recorded_rule}</p>{/if}
{/if}

<style>
  .nav {
    margin: 0;
  }

  svg {
    display: block;
    width: 100%;
    height: auto;
  }

  .base {
    stroke: var(--line);
  }

  .gap {
    stroke: var(--line2);
    stroke-dasharray: 2 3;
  }

  .book {
    fill: none;
    stroke: var(--ink);
    stroke-width: 1.6;
  }

  .val {
    fill: none;
    stroke: var(--ink3);
    stroke-width: 1.4;
    stroke-dasharray: 4 3;
  }

  .pt {
    fill: var(--bg);
    stroke: var(--ink);
    stroke-width: 1.4;
  }

  .ax {
    font-size: 10px;
    fill: var(--ink3);
  }

  .ax.end {
    text-anchor: end;
  }

  .leg {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 14px;
    margin-top: 4px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .k {
    display: inline-block;
    width: 14px;
    height: 0;
    margin-right: 5px;
    vertical-align: middle;
    border-top: 2px solid var(--ink);
  }

  .k.val {
    border-top: 2px dashed var(--ink3);
  }

  .sub,
  .dim {
    margin: 2px 0 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .sub {
    color: var(--ink2);
  }
</style>
