<script lang="ts">
  /**
   * 피오트로스키 9항목(실적·밸류 절 맨 위 오른쪽 · 정민님 10-19) — 생산자 `piotroski` 그대로: 점수 n/9 · 비교 기간(회계연도 + 덮는 달력 달),
   * 9항목 3×3 격자(충족 ✓ · 미충족 ✗ · 평가 보류 ·, 보류 사유는 칸 툴팁). 원 판본 같은 메타는 출처 표지. 점수를 다시 매기지 않는다.
   */
  import type { FinancialsBody } from '../../../data/instrument';
  import { parsePiotroskiEvidence, piotroskiBasisLabel } from '../../../data/piotroskiEvidence';
  import { say } from '../../../glossary';
  import { tip } from '../../../shell/tooltip.svelte';
  import Blank from '../../../widgets/state/Blank.svelte';
  import SourceNote from '../SourceNote.svelte';
  import { financialReason, monthsLabel, periodSpan, type FinancialPeriodRow } from '../financialView';

  let { body, rows = [] }: { body: FinancialsBody; /** 기간 행(비교 기간의 달력 달을 찾는 데만). */ rows?: readonly FinancialPeriodRow[] } = $props();

  type Row = Record<string, unknown>;
  const pio = $derived(body.piotroski.value && typeof body.piotroski.value === 'object' ? (body.piotroski.value as Row) : null);
  const reading = $derived.by(() => {
    try {
      return { value: parsePiotroskiEvidence(pio), error: null };
    } catch (error) {
      return { value: null, error: error instanceof Error ? error.message : '재무 품질 근거 확인 필요' };
    }
  });
  const comps = $derived(reading.value?.components ?? []);
  const missing = $derived(reading.value?.missing ?? new Set<string>());

  /** 비교 기간 이름(서버 `current_period` · `prior_period`, 예 `2026 FY`) + 그 연간 행의 달력 달. */
  function periodText(raw: unknown): string {
    const text = typeof raw === 'string' ? raw : '—';
    const row = rows.find((r) => r.period === text);
    const months = monthsLabel(periodSpan(row));
    return months ? `${text} · ${months}` : text;
  }
</script>

{#if pio && comps.length}
  <p class="score">
    <b class="tnum">{pio.f_score ?? '—'}<span>/9</span></b>
    <span class="meta">
      <span>관측 {pio.coverage ?? '—'}/9</span>
      <span class="tnum">{periodText(pio.current_period)} 대 {periodText(pio.prior_period)}</span>
    </span>
  </p>
  <ul class="grid">
    {#each comps as [code, ok] (code)}
      {@const unseen = missing.has(code) || ok === null}
      {@const why = unseen ? financialReason(reading.value?.reasons.get(code) ?? null) || '필수 입력 근거 부족' : null}
      <li class:ok={!unseen && ok === true} class:no={!unseen && ok === false} class:unseen use:tip={why ? `평가 보류 — ${why}` : null}>
        <span class="mk" aria-hidden="true">{unseen ? '·' : ok ? '✓' : '✗'}</span>
        <span class="nm">{say('piotroskiItem', code, code)}</span>
        <span class="sr">{unseen ? '평가 보류' : ok ? '충족' : '미충족'}</span>
      </li>
    {/each}
  </ul>
  {#if reading.value}
    <p class="foot">
      <SourceNote
        lines={[
          piotroskiBasisLabel(reading.value.basis),
          pio.cfo_proxy_used === true ? '영업현금흐름 대리값 사용' : null,
          '기간 비교 제외 항목은 관측 수에 넣지 않음',
          `현재 원 판본 ${reading.value.currentPin}`,
          reading.value.priorPin ? `직전 원 판본 ${reading.value.priorPin}` : '직전 원 판본 별도 보존 없음',
        ]}
      />
    </p>
  {/if}
{:else}
  <Blank reason={reading.error ?? body.piotroski.blank_reason} compact />
{/if}

<style>
  .score {
    display: flex;
    align-items: baseline;
    gap: 12px;
    margin: 0 0 8px;
  }

  .score b {
    font-family: var(--f-mono);
    font-size: 28px;
    font-weight: 600;
    line-height: 1;
    color: var(--ink);
  }

  .score b span {
    font-size: var(--fs-15);
    font-weight: 500;
    color: var(--ink3);
  }

  .meta {
    display: grid;
    gap: 2px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    margin: 0;
    padding: 0;
    list-style: none;
    border-top: 1px solid var(--line);
  }

  .grid li {
    display: flex;
    align-items: baseline;
    gap: 6px;
    min-width: 0;
    padding: 8px 8px 8px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .mk {
    flex: none;
    width: 12px;
    text-align: center;
    font-weight: 600;
  }

  .ok .mk {
    color: var(--ok);
  }

  .ok .nm {
    color: var(--ink);
  }

  .no .mk {
    color: var(--crit);
  }

  .unseen {
    color: var(--ink3);
  }

  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }

  .foot {
    margin: 6px 0 0;
  }

  /* 폰(시트 안): 9항목 한 줄씩 — 3×3 이 칸마다 두 줄로 접히던 것. */
  @media (max-width: 760px) {
    .meta {
      font-size: 13px;
    }

    .grid {
      grid-template-columns: minmax(0, 1fr);
    }

    .grid li {
      min-height: 44px;
      align-items: center;
      padding: 10px 0;
      font-size: 15px;
    }
  }
</style>
