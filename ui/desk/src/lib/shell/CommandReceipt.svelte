<script lang="ts">
  /**
   * §22 명령 영수증 한 건(ui.human_command_receipt.v1) — 명령 id · 무엇 · 대상 · 사유 · 원장 상태 · 판정 · 거부 사유 원문 ·
   * revision(화면이 본 값 → 원장이 본 값) · 시각. P-11 결과와 P-10 기록이 같이 쓴다. 값은 서버 영수증 그대로.
   */
  import type { Receipt } from '../data/commands';
  import { kstStamp } from '../format';
  import { reasonText } from '../blank';
  import { say } from '../glossary';
  import { now } from '../now.svelte';
  import { conditionView } from '../reasons.svelte';
  import { tip } from './tooltip.svelte';

  let { receipt, compact = false }: { receipt: Receipt; compact?: boolean } = $props();

  const stale = $derived(receipt.ledger?.stale_observed ?? []);
  const waiting = $derived(!receipt.in_flight && (receipt.phase === 'RECEIVED' || receipt.phase === 'DISPATCHED'));
  /**
   * 거부 설명 — 런타임이 `코드: 설명` 으로 적은 것(실거래 켜기 거부 · 집행이 넘긴 막힘 코드)은 사전 말로 쓰고 원문은 툴팁.
   * 사전에 없는 코드나 그냥 문장은 원문 그대로.
   */
  const refusal = $derived.by(() => {
    const detail = receipt.ledger?.rejection?.detail ?? null;
    if (detail === null) return null;
    const view = conditionView(detail, ['exec']);
    return view.known ? { text: view.text, tip: view.tip } : { text: detail, tip: null };
  });
</script>

<div class="receipt" class:compact data-phase={receipt.phase}>
  <p class="head">
    <!-- 바뀐 단어만 --dur-flash 감쇠 강조(명세 "영수증이 바뀐다") — 단계가 바뀔 때마다 다시. -->
    {#key receipt.phase}<span class="phase fresh">{say('commandPhase', receipt.phase)}{waiting ? ' — 전달이 끝나지 않아 다음 stock-human 실행 때 복구' : ''}</span>{/key}
    · {say('humanCommand', receipt.kind, `명령 종류 값 없음 — ${reasonText(null)}`)}
    {#if receipt.target}· 대상 <span class="mono">{receipt.target.kind}:{receipt.target.id}</span>{/if}
    {#if receipt.ledger?.received_at}· 접수 {kstStamp(receipt.ledger.received_at, now.ms)}{:else if receipt.asked_at}· 요청 {kstStamp(receipt.asked_at, now.ms)}{/if}
  </p>
  <p class="line">명령 id <span class="mono">{receipt.command_id}</span></p>
  <p class="line">사유 — {receipt.reason ?? reasonText(receipt.reason_blank_reason)}</p>
  {#if receipt.ledger}
    {#if !compact}<p class="line">원장 판정 — {say('commandIntake', receipt.ledger.intake)}{#if receipt.ledger.applied_at} · 적용 {kstStamp(receipt.ledger.applied_at, now.ms)}{/if}</p>{/if}
    {#if receipt.ledger.rejection}
      <p class="line refused">거부 — {say('rejectReason', receipt.ledger.rejection.reason)} · <span use:tip={refusal?.tip ?? null}>{refusal?.text ?? receipt.ledger.rejection.detail}</span></p>
    {/if}
  {:else if (!compact || receipt.phase === 'UNKNOWN') && receipt.ledger_blank_reason}
    <p class="line dim">{receipt.ledger_blank_reason}</p>
  {/if}
  <p class="line">
    revision — 화면 {receipt.expected_revision ?? '—'}
    {#each stale as s (s.stage)}
      · {s.stage === 'INTAKE' ? '접수' : '전달'} 때 원장 {s.current_revision}(바뀐 채 보호 명령으로 통과 · 기록)
    {/each}
  </p>
  {#if receipt.door_error}<p class="line refused">전달 — {receipt.door_error}</p>{/if}
</div>

<style>
  .fresh {
    animation: fresh var(--dur-flash) var(--ease);
  }

  @keyframes fresh {
    from {
      background: color-mix(in srgb, var(--pt) 22%, transparent);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .fresh {
      animation: none;
    }
  }

  :global(:root[data-motion='reduce']) .fresh {
    animation: none;
  }

  .receipt {
    display: grid;
    gap: 4px;
    padding: 10px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .receipt.compact {
    padding: 8px 0;
  }

  .head {
    color: var(--ink);
    font-size: var(--fs-14);
  }

  .phase {
    font-weight: 600;
  }

  .receipt[data-phase='APPLIED'] .phase {
    color: var(--ink);
    font-weight: 600;
  }

  .receipt[data-phase='REJECTED'] .phase,
  .receipt[data-phase='FAILED'] .phase,
  .receipt[data-phase='UNKNOWN'] .phase {
    color: var(--ink);
    font-weight: 600;
  }

  .refused {
    color: var(--ink);
    font-weight: 600;
  }

  .dim {
    color: var(--ink3);
  }

  .line {
    overflow-wrap: anywhere;
  }

  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-12);
  }
</style>
