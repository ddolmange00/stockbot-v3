<script lang="ts">
  /**
   * 밸류에이션 값(밸류에이션 절 · 2026-10-14 개편 — 옛 재무 탭의 밸류에이션 칸) — 분석 정본 `valuation` 의 값 있는 칸만:
   * 기준가 · PER · PBR · EPS · BPS · 순부채(큰 금액은 조·억 원 / $B·M — 명세 문제 10, 음수면 "순현금") · 이자보상. 지표별 입력·기간은 펼침.
   * 기준(가격·EPS 기간)을 한 곳에서 밝히는 계약(백엔드 공백 G4 — 8f `valuation_basis`)이 오기 전까지는 서버가 준 기준가·시각만 적는다.
   */
  import type { FinancialsBody } from '../../../data/instrument';
  import Blank from '../../../widgets/state/Blank.svelte';
  import SourceNote from '../SourceNote.svelte';
  import ValuationInputs from '../ValuationInputs.svelte';
  import { kstShort, krwText, numberText, usdText } from '../view';

  let { body, market }: { body: FinancialsBody; market: 'KR' | 'US' } = $props();

  type Row = Record<string, unknown>;
  const val = $derived(body.valuation.value && typeof body.valuation.value === 'object' ? (body.valuation.value as Row) : null);
  const money = (v: number) => (market === 'KR' ? krwText(v) : usdText(v));
  const VAL_ROWS: { key: string; label: (v: number) => string; fmt: (v: number) => string }[] = [
    { key: 'price', label: () => '기준가', fmt: numberText },
    { key: 'per', label: () => 'PER', fmt: (v) => `${v.toFixed(1)}배` },
    { key: 'pbr', label: () => 'PBR', fmt: (v) => `${v.toFixed(2)}배` },
    { key: 'eps', label: () => 'EPS', fmt: numberText },
    { key: 'bps', label: () => 'BPS', fmt: numberText },
    // 순부채 < 0 = 현금이 차입보다 많음(정의의 다른 이름일 뿐, 판정 아님).
    { key: 'net_debt', label: (v) => (v < 0 ? '순현금(순부채 음수)' : '순부채'), fmt: (v) => money(v) },
    { key: 'interest_coverage', label: () => '이자보상 · 현금지급 기준', fmt: (v) => `${v.toFixed(1)}배` },
  ];
  const rows = $derived(val ? VAL_ROWS.filter((r) => typeof val[r.key] === 'number' && Number.isFinite(val[r.key] as number)) : []);
</script>

{#if rows.length && val}
  <dl class="read">
    {#each rows as r (r.key)}
      {@const v = val[r.key] as number}
      <div><dt>{r.label(v)}</dt><dd class="tnum">{r.fmt(v)}</dd></div>
    {/each}
  </dl>
  <p class="legend"><SourceNote lines={[typeof val.as_of === 'string' ? `기준 ${kstShort(val.as_of)}` : null, typeof val.pbr_source === 'string' ? `PBR 원천 ${val.pbr_source}` : null]} /></p>
{:else}
  <Blank reason={body.valuation.blank_reason} compact />
{/if}
{#if val}<ValuationInputs valuation={val} />{/if}

<style>
  .read {
    display: grid;
    max-width: 560px;
  }

  .read div {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 5px 0;
    border-bottom: 1px solid var(--line);
  }

  dt {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  dd {
    font-size: var(--fs-14);
    color: var(--ink);
  }

  .legend {
    margin-top: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
