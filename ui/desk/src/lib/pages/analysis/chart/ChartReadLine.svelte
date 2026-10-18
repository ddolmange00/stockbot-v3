<script lang="ts">
  /**
   * 차트 읽기 한 줄(2026-10-14 개편 D3 가 · 명세 문제 2) — 겹침 예산 보기에서 차트 위에 그리지 않은 것을 차트 아래 말로:
   * 차트 패턴(이름·상태) · 거래 집중 · 가치 영역 · 위 매물대 · 전일 고저 · 분석용 셋업 수. 값은 서버 값 그대로(일봉 겹침 `patterns` ·
   * `setups`, 분석 정본 기술지표) — 판정·점수를 새로 만들지 않는다. [차트 읽기]를 누르면 이것들이 차트 위에 그려진다.
   */
  import type { ChartOverlays } from '../../../data/instrument';
  import { tip } from '../../../shell/tooltip.svelte';
  import { patternLegend } from '../patterns';
  import { setupLegend } from '../setups';
  import { field, numberText } from '../view';

  let {
    overlays,
    technicals = null,
    onread,
  }: {
    overlays: ChartOverlays | null;
    /** 분석 정본 기술지표(`overview.technicals.value`). */
    technicals?: unknown;
    /** [차트 위에 그리기] — 부모가 차트 읽기를 켠다. */
    onread: () => void;
  } = $props();

  /** 거래 집중 · 가치 영역은 일봉 겹침 값(서버 `volume_profile.value_area`)이 먼저, 없으면 분석 정본 기술지표. */
  const area = $derived(overlays?.volume_profile?.value_area ?? null);
  const num = (k: string): number | null => {
    const own = k === 'vp_poc' ? area?.poc : k === 'vp_vah' ? area?.vah : k === 'vp_val' ? area?.val : undefined;
    if (own !== undefined && own !== null) return own;
    const v = field(technicals, k);
    return typeof v === 'number' && Number.isFinite(v) ? v : null;
  };
  const span = (a: number | null, b: number | null) => (a !== null && b !== null ? `${numberText(Math.min(a, b))}–${numberText(Math.max(a, b))}` : null);

  const items = $derived.by(() => {
    const out: { text: string; tip: string | null }[] = [];
    for (const p of overlays?.patterns?.items ?? []) out.push({ text: patternLegend(p), tip: '일봉 스캔 검출기의 두 선 — 관측 전용, 매매 규칙 아님' });
    const poc = num('vp_poc');
    if (poc !== null) out.push({ text: `거래 집중 ${numberText(poc)}`, tip: '최근 거래량이 가장 많이 쌓인 가격' });
    const va = span(num('vp_val'), num('vp_vah'));
    if (va) out.push({ text: `가치 영역 ${va}`, tip: '거래량의 대부분이 쌓인 가격대' });
    const supply = span(num('supply_zone_lo'), num('supply_zone_hi'));
    if (supply) out.push({ text: `위 매물대 ${supply}`, tip: null });
    const ph = num('prior_high');
    const pl = num('prior_low');
    if (ph !== null || pl !== null) out.push({ text: `전일 고 ${ph === null ? '—' : numberText(ph)} · 저 ${pl === null ? '—' : numberText(pl)}`, tip: null });
    const setups = overlays?.setups?.items ?? [];
    if (setups.length) out.push({ text: `분석용 셋업 ${setups.length}건`, tip: `${setups.map((s) => setupLegend(s)).join(' / ')} — 봇 후보가 아닌 분석용 판정` });
    return out;
  });
</script>

{#if items.length}
  <p class="read">
    <span class="k">차트 읽기</span>
    {#each items as it, i (i)}<span class="it" use:tip={it.tip}>{it.text}</span>{/each}
    <button type="button" class="draw" onclick={onread}>차트 위에 그리기</button>
  </p>
{/if}

<style>
  .read {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 14px;
    padding-top: 6px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .k {
    color: var(--ink3);
  }

  .it {
    overflow-wrap: anywhere;
  }

  .draw {
    padding: 1px 8px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-12);
    color: var(--ink);
    transition: background var(--dur-hover) var(--ease);
  }

  .draw:hover {
    background: var(--s2);
  }

  .draw:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }
</style>
