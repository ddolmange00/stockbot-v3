<script lang="ts">
  /**
   * 리스크 예산(Z2 · P3, 2026-10-08 러너 진실 블록) — 서버 `risk_budget` 그대로. 사용 = 열린 로트의 동결 1R 합 ÷ 플래너 자본 기준(원가).
   * 막대 = 사용 %, 옆 표식 = 지금 손절 기준 위험(at_stop) · 커널 약정 위험(committed) — 셋을 더하지 않는다. 경고 기준선(heat 6%)은
   * 서버가 `DISPLAY_ONLY` 로 준 표시용 눈금일 뿐 판정이 아니다(넘어도 색을 바꾸지 않음, STR-22 차단 없음).
   * `by` = 로트별 동결 1R 표(P3). `compact` = 자동매매 Z2 한 덩이(시안 10-19: 이름 · 값 한 줄 → 막대 → 보조 한 줄).
   */
  import type { RiskBudget } from '../../data/runtime';
  import { tip } from '../../shell/tooltip.svelte';
  import { decimalText, moneyText } from './view';

  /** `blank` = 값이 없을 때 서버가 밝힌 사유(러너 원천 미준비 · 계좌 없음 등). */
  let { budget, by = false, compact = false, blank = null }: { budget: RiskBudget | null; by?: boolean; compact?: boolean; blank?: string | null } = $props();

  const pct = (bp: number | null) => (bp === null ? '—' : `${(bp / 100).toFixed(2)}%`);
  const scale = $derived(
    budget ? Math.max(budget.reference.heat_warning_bp ?? 0, budget.used_bp ?? 0, budget.at_stop_risk_bp ?? 0, budget.committed_risk_bp ?? 0) * 1.15 || 1 : 1,
  );
  const at = (bp: number | null) => `${Math.min(100, ((bp ?? 0) / scale) * 100)}%`;
</script>

{#if budget && compact}
  {@const b = budget}
  <div class="rb compact">
    <p class="ch">
      <span class="k">위험 예산</span>
      <span class="tnum mono">{b.used !== null ? moneyText(b.used, b.currency) : '—'} / {b.capital_base !== null ? moneyText(b.capital_base, b.currency) : '—'} · {pct(b.used_bp)}</span>
    </p>
    <div class="track" role="img" aria-label="리스크 예산 사용 {pct(b.used_bp)}, 경고 기준선 {pct(b.reference.heat_warning_bp)}(표시용)">
      <span class="fill" style:width={at(b.used_bp)}></span>
      {#if b.at_stop_risk_bp !== null}<span class="mark stop" style:left={at(b.at_stop_risk_bp)} use:tip={`지금 손절 기준 위험 ${pct(b.at_stop_risk_bp)}`}></span>{/if}
      {#if b.reference.heat_warning_bp !== null}<span class="ref" style:left={at(b.reference.heat_warning_bp)} use:tip={b.reference.source}></span>{/if}
    </div>
    <!-- 보조 한 줄 — 트레이더 말(정민님 10-26): 지금 손절선에서 다 손절되면 · 걸린 진입 주문까지 · 종목당 한도. 원어(1R · 약정)는 툴팁. -->
    <p class="dim tnum" use:tip={[`지금 손절 기준 위험 ${pct(b.at_stop_risk_bp)} · 커널 약정 위험(체결분 + 걸린 분할매수 · 진입 주문) ${pct(b.committed_risk_bp)}${b.reference.per_name_1r_bp !== null ? ` · 종목당 1R ${pct(b.reference.per_name_1r_bp)}` : ''}`, b.blank_reason].filter(Boolean).join(' · ')}>
      전부 손절 시 {pct(b.at_stop_risk_bp)} · 걸린 주문 포함 {pct(b.committed_risk_bp)}{#if b.reference.per_name_1r_bp !== null} · 종목당 한도 {pct(b.reference.per_name_1r_bp)}{/if}{#if b.positions_without_1r > 0} · 손절선 없는 보유 {b.positions_without_1r}{/if}
    </p>
  </div>
{:else if budget}
  {@const b = budget}
  <div class="rb">
    <!-- 자본 기준 · 산식 문장(서버 blank_reason — 러너 사이징 자본과 표시 기준의 차이)은 화면 글자가 아니라 이 줄의 툴팁(2026-11-02 화면 점검). -->
    <p class="head" use:tip={b.blank_reason}>
      <span class="k">위험 예산 사용</span>
      <b class="tnum">{pct(b.used_bp)}</b>
      <span class="dim tnum">진입 위험 합 {b.used !== null ? moneyText(b.used, b.currency) : '—'} / 자본 기준 {b.capital_base !== null ? moneyText(b.capital_base, b.currency) : '—'} · 열린 {b.positions}건</span>
    </p>
    <div class="track" role="img" aria-label="리스크 예산 사용 {pct(b.used_bp)}, 경고 기준선 {pct(b.reference.heat_warning_bp)}(표시용)">
      <span class="fill" style:width={at(b.used_bp)}></span>
      {#if b.at_stop_risk_bp !== null}<span class="mark stop" style:left={at(b.at_stop_risk_bp)} use:tip={`지금 손절 기준 위험 ${pct(b.at_stop_risk_bp)}`}></span>{/if}
      {#if b.reference.heat_warning_bp !== null}
        <span class="ref" style:left={at(b.reference.heat_warning_bp)} use:tip={b.reference.source}></span>
      {/if}
    </div>
    <p class="dim tnum" use:tip={b.reference.heat_warning_bp !== null ? `점선 = 경고 기준선 ${pct(b.reference.heat_warning_bp)} — 표시용, 넘어도 막지 않음` : null}>
      전부 손절 시 {pct(b.at_stop_risk_bp)} · 걸린 주문 포함 {pct(b.committed_risk_bp)}{#if b.reference.heat_warning_bp !== null} · 경고선 {pct(b.reference.heat_warning_bp)}{/if}{#if b.reference.per_name_1r_bp !== null} · 종목당 한도 {pct(b.reference.per_name_1r_bp)}{/if}
    </p>
    {#if b.positions_without_1r > 0}<p class="note">진입 위험이 없는 보유 {b.positions_without_1r}건 — 사용 합에서 빠짐</p>{/if}
    {#if by && b.by_position.length}
      <div class="tbl-wrap">
        <table class="tbl">
          <thead><tr><th>로트</th><th class="num">진입 위험</th><th class="num">지금 손절 기준</th><th class="num">걸린 주문 포함</th></tr></thead>
          <tbody>
            {#each b.by_position as r (r.position_id)}
              <tr use:tip={r.blank_reason}>
                <td class="mono">{r.instrument_id}</td>
                <td class="num tnum">{r.frozen_1r !== null ? decimalText(r.frozen_1r) : '—'}</td>
                <td class="num tnum">{r.at_stop_risk !== null ? decimalText(r.at_stop_risk) : '—'}</td>
                <td class="num tnum">{r.committed_risk !== null ? decimalText(r.committed_risk) : '—'}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  </div>
{:else}
  <p class="dim" use:tip={blank}>위험 예산 없음</p>
{/if}

<style>
  .rb {
    display: grid;
    gap: 6px;
    min-width: 0;
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 10px;
    margin: 0;
  }

  .k {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .rb.compact {
    gap: 4px;
  }

  .ch {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    margin: 0;
    font-size: var(--fs-12);
  }

  .compact .k {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .mono {
    font-family: var(--f-mono);
  }

  .compact .track {
    height: 6px;
    border-radius: 3px;
    background: var(--s3);
  }

  .compact .fill {
    border-radius: 3px;
    background: var(--ink);
  }

  .head b {
    font-size: var(--fs-16);
  }

  .track {
    position: relative;
    height: 8px;
    border-radius: 4px;
    background: var(--s2);
  }

  .fill {
    position: absolute;
    inset: 0 auto 0 0;
    border-radius: 4px;
    background: var(--ink2);
    transition: width var(--dur-drawer) var(--ease);
  }

  .mark,
  .ref {
    position: absolute;
    top: -3px;
    bottom: -3px;
    width: 0;
  }

  .mark.stop {
    border-left: 2px solid var(--ink);
  }

  .ref {
    border-left: 1px dashed var(--ink3);
  }

  .dim,
  .note {
    margin: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .note {
    color: var(--ink2);
  }

  .tbl-wrap {
    overflow-x: auto;
  }

  .tbl {
    width: 100%;
    font-size: var(--fs-12);
    border-collapse: collapse;
  }

  .tbl th,
  .tbl td {
    padding: 4px 6px;
    border-bottom: 1px solid var(--line);
    text-align: left;
  }

  .tbl .num {
    text-align: right;
  }

  /* 폰 — 글자는 13px 아래로 두지 않는다(정민님 10-26 폰 문법). 막대 · 표식은 그대로. */
  @media (max-width: 760px) {
    .ch,
    .compact .k,
    .dim,
    .note,
    .tbl {
      font-size: var(--fs-13);
    }

    .ch {
      flex-wrap: wrap;
      gap: 2px 12px;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .fill {
      transition: none;
    }
  }
</style>
