<script lang="ts">
  /**
   * 지표 판정 한 칸 — 생산자 `metric_evaluations.v1` 의 비교(섹터 동료 · 자기 연간 이력)를 옮긴다:
   * "섹터 149종목 중 높음 · 유리" / "자기 3년 중 높음 · 유리". 위치(높음·중간·낮음)와 판정(유리·중립·불리)은 생산자 코드 그대로,
   * 백분위·순위·중앙값·기준 시각은 툴팁. 비교할 수 없으면 생산자 사유 한 줄(흐림).
   */
  import type { MetricComparison } from '../../data/instrument';
  import { say } from '../../glossary';
  import { tip } from '../../shell/tooltip.svelte';
  import { kstShort, numberText } from './view';

  let {
    c,
    kind,
    rule = null,
    compact = false,
  }: { c: MetricComparison | null; kind: 'sector' | 'self'; rule?: string | null; compact?: boolean } = $props();

  const ready = $derived(c !== null && c.status === 'READY' && c.position !== null);
  const scope = $derived(
    compact ? (kind === 'sector' ? '섹터' : `${c?.sample ?? '—'}년`) : kind === 'sector' ? `섹터 ${c?.sample ?? '—'}종목 중` : `자기 ${c?.sample ?? '—'}년 중`,
  );
  const detail = $derived.by(() => {
    if (!c) return null;
    if (kind === 'sector') {
      const span = c.peer_as_of_min && c.peer_as_of_max ? `동료 기준 ${kstShort(c.peer_as_of_min)} ~ ${kstShort(c.peer_as_of_max)}` : null;
      return [
        c.group ? `비교군 ${c.group} ${c.sample ?? '—'}종목` : null,
        c.percentile !== null ? `백분위 ${c.percentile}` : null,
        c.rank_high !== null ? `큰 값 순 ${c.rank_high}위` : null,
        c.median !== null ? `중앙값 ${numberText(c.median)}` : null,
        span,
        rule ? `규칙 ${rule}` : null,
      ]
        .filter(Boolean)
        .join(' · ');
    }
    const pairs = c.periods.map((p, i) => `${p ?? '—'} ${c.values[i] === null || c.values[i] === undefined ? '—' : numberText(c.values[i])}`);
    return [pairs.join(' · '), c.percentile !== null ? `백분위 ${c.percentile}` : null, rule ? `규칙 ${rule}` : null].filter(Boolean).join(' · ');
  });
</script>

{#if ready && c}
  <span class="v" use:tip={detail}>
    <span class="scope">{scope}</span>
    <span class="pos">{say('metricPosition', c.position)}</span>
    {#if c.verdict}<span class="chip {c.verdict.toLowerCase()}">{say('metricVerdict', c.verdict)}</span>{/if}
  </span>
{:else if c?.blank_reason}
  <span class="na" use:tip={c.blank_reason}>{kind === 'sector' ? '섹터 비교 불가' : '이력 비교 불가'}</span>
{/if}

<style>
  .v {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .pos {
    color: var(--ink2);
  }

  .chip {
    padding: 0 5px;
    border-radius: var(--r-chip);
    font-size: var(--fs-12);
    line-height: 18px;
  }

  .favorable {
    color: var(--ink);
    font-weight: 600;
    background: rgb(52 209 164 / 0.1);
  }

  .unfavorable {
    color: var(--ink);
    font-weight: 600;
    background: rgb(255 122 69 / 0.1);
  }

  .neutral {
    color: var(--ink2);
    background: var(--s2);
  }

  .na {
    font-size: var(--fs-12);
    color: var(--ink3);
    text-decoration: underline dotted;
    text-underline-offset: 3px;
  }
</style>
