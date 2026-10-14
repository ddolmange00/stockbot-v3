<script lang="ts">
  /**
   * 피오트로스키 9항목(재무제표 절 · 2026-10-14 개편 — 옛 재무 탭) — 생산자 `piotroski` 그대로: 점수 · 관측 항목 수 · 비교 기간, 항목마다
   * 충족 ✓ · 미충족 ✗ · 평가 보류(사유). 원 판본 같은 메타는 출처 표지. 점수를 다시 매기지 않는다.
   */
  import type { FinancialsBody } from '../../../data/instrument';
  import { parsePiotroskiEvidence, piotroskiBasisLabel } from '../../../data/piotroskiEvidence';
  import { say } from '../../../glossary';
  import Blank from '../../../widgets/state/Blank.svelte';
  import SourceNote from '../SourceNote.svelte';
  import { financialReason } from '../financialView';

  let { body }: { body: FinancialsBody } = $props();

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
</script>

{#if pio && comps.length}
  <p class="score">
    <b class="tnum">{pio.f_score ?? '—'}점</b>
    <span class="dim">관측 {pio.coverage ?? '—'}/9항목 · {String(pio.current_period ?? '—')} 대 {String(pio.prior_period ?? '—')}</span>
  </p>
  <ul class="check">
    {#each comps as [code, ok] (code)}
      {@const unseen = missing.has(code) || ok === null}
      <li class:ok={!unseen && ok === true} class:no={!unseen && ok === false} class:unseen>
        <span class="mk" aria-hidden="true">{unseen ? '·' : ok ? '✓' : '✗'}</span>
        <span>{say('piotroskiItem', code, code)}</span>
        {#if unseen}<span class="dim">평가 보류 · {financialReason(reading.value?.reasons.get(code) ?? null) || '필수 입력 근거 부족'}</span>{/if}
      </li>
    {/each}
  </ul>
  {#if pio.cfo_proxy_used === true}<p class="dim">영업현금흐름 대리값 사용</p>{/if}
  {#if reading.value}
    <p class="dim">{piotroskiBasisLabel(reading.value.basis)} · 기간 비교 제외 항목은 관측 수에 포함하지 않습니다.</p>
    <SourceNote lines={[`현재 원 판본 ${reading.value.currentPin}`, reading.value.priorPin ? `직전 원 판본 ${reading.value.priorPin}` : '직전 원 판본 별도 보존 없음']} />
  {/if}
{:else}
  <Blank reason={reading.error ?? body.piotroski.blank_reason} compact />
{/if}

<style>
  .score {
    display: flex;
    align-items: baseline;
    gap: 10px;
  }

  .score b {
    font-size: var(--fs-20);
  }

  .check {
    display: grid;
    margin-top: 6px;
    max-width: 560px;
  }

  .check li {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 8px;
    align-items: baseline;
    padding: 4px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .mk {
    width: 14px;
    text-align: center;
  }

  .ok .mk {
    color: var(--ok);
  }

  .no .mk {
    color: var(--crit);
  }

  .unseen {
    color: var(--ink3);
  }

  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
