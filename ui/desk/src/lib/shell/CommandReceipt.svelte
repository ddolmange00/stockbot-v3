<script lang="ts">
  /**
   * §22 명령 영수증 한 건(ui.human_command_receipt.v1) — 명령 id · 무엇 · 대상 · 사유 · 원장 상태 · 판정 · 거부 사유 원문 ·
   * revision(화면이 본 값 → 원장이 본 값) · 시각. P-11 결과와 P-10 기록이 같이 쓴다. 값은 서버 영수증 그대로.
   */
  import { innerCause, isTakeProfitIntent, orderEndedOf, type Receipt, type ReceiptHandoff } from '../data/commands';
  import { kstStamp } from '../format';
  import { reasonText } from '../blank';
  import { say } from '../glossary';
  import { now } from '../now.svelte';
  import { conditionView } from '../reasons.svelte';
  import { tip } from './tooltip.svelte';

  /** note = 주문이 걸려 있는 동안 같이 보일 문장(실거래 지정가 매도의 백업 손절 — 주문 창이 보낼 때 정한다). */
  let { receipt, compact = false, note = null }: { receipt: Receipt; compact?: boolean; note?: string | null } = $props();

  /** 주문이 걸려 있거나 걸릴 참인가 — 러너가 아직 답하지 않았거나 나가 진행 중 · 기다리는 중. 끝났거나 거부됐으면 아님. */
  const resting = $derived(
    receipt.phase !== 'REJECTED' &&
      receipt.phase !== 'FAILED' &&
      (receipt.handoff === null || receipt.handoff.reading === 'WORKING' || receipt.handoff.reading === 'ISSUED' || receipt.handoff.reading === 'WAITING'),
  );

  const stale = $derived(receipt.ledger?.stale_observed ?? []);
  const waiting = $derived(!receipt.in_flight && (receipt.phase === 'RECEIVED' || receipt.phase === 'DISPATCHED'));
  /**
   * 거부 설명 — 런타임이 `코드: 설명` 으로 적은 것(실거래 켜기 거부 · 집행이 넘긴 막힘 코드)은 사전 말로 쓰고 원문은 툴팁.
   * 사전에 없는 코드나 그냥 문장은 원문 그대로.
   */
  /**
   * 사전 말 한 마디 — 집행(사람 주문 결과 · 거부 원인), 그다음 관문(호가 상태 QUOTE_* · 범위 킬 KILL_SCOPE_ENGAGED 는 관문의 코드).
   * 없으면 null(원문은 툴팁에만).
   */
  function codeWord(code: string | null): string | null {
    if (!code) return null;
    // 초안 · 수수료 · 테이프 · 순번 거부는 같은 뜻으로 데스크 · 포지션 · 스캔 소유에 있다(de U5a 원인).
    // 주문의 거부는 러너가 읽는 규칙 그대로(de refusal_code) — 증권사 거절 분류는 broker 소유. 시스템이 주문을 거두는 취소 사유
    // (킬 · 창 닫힘 · VI · 청산)는 사다리(ladder) 소유.
    const view = conditionView(code, ['exec', 'gate', 'desk', 'position', 'scan', 'broker', 'arbitration', 'ladder']);
    return view.known ? view.text : null;
  }

  /**
   * 러너가 이 사람 주문에 한 일 한 줄 — 서버의 reading 을 문장으로(판정은 서버 것). 시장가 매수의 지정가는 최대 체결가로 부른다.
   */
  function handoffLine(h: ReceiptHandoff): { text: string; warn: boolean; tip: string } {
    const o = h.order;
    const price = o?.limit_price ? (o.ceiling ? `최대 체결가 ${o.limit_price}` : `지정가 ${o.limit_price}`) : '시장가';
    const why = codeWord(o?.refusal ?? null) ?? codeWord(h.cause);
    const tip = [h.code ? `코드 ${h.code}` : null, `원인 ${h.cause}`, o?.refusal ? `거부 ${o.refusal}` : null].filter((x) => x !== null).join(' · ');
    // 정정이 낸 새 주문(MODIFY_REPLACED, 원인 = 새 주문 id) — 그 주문의 지금 상태 앞에 정정됐다는 말.
    const replaced = h.code === 'MODIFY_REPLACED' ? '정정됨 · 새 ' : '';
    // 익절선에 닿아 나간 익절 주문의 취소(원인 = 그 주문 id) — 그 주문만 거두고 익절선은 남는다(de ad3a37ca5).
    const takeProfit = receipt.kind === 'ORDER_CANCEL' && isTakeProfitIntent(h.cause);
    switch (h.reading) {
      case 'WORKING':
        return {
          text: `${replaced}주문 나감 — ${price} · ${o?.filled ?? '0'}/${o?.qty ?? '?'}주 체결, 남은 ${o?.remaining ?? '?'}주가 ${o?.limit_price ?? '그 가격'}에 걸려 있음(취소 · 정정 가능)`,
          warn: false,
          tip,
        };
      case 'FILLED':
        return { text: `${replaced}${replaced ? '주문 ' : ''}체결 완료 — ${o?.filled ?? ''}주 · ${price}`, warn: false, tip };
      case 'CANCELLED':
        if (takeProfit) return { text: '익절 주문 거둠 — 익절선은 남아 다음에 닿으면 다시 나감(멈추려면 익절선 해제)', warn: false, tip };
        return { text: `${replaced}주문 취소됨${o ? ` — ${o.filled}/${o.qty}주 체결 뒤` : ''}`, warn: false, tip };
      case 'REJECTED':
        // 안전 감사 6차: 사람의 매수(또는 출처를 적지 않은 매수)를 지키느라 거래처가 매도를 보내지 않음 — 아래 줄이 그 매수.
        if (o?.refusal_detail === 'OPPOSITE_BUY_KEPT') {
          return { text: '매도를 보내지 않음 — 같은 종목에 사람이 낸(또는 출처를 적지 않은) 매수가 걸려 있음 · 그 매수를 취소하면 매도가 나감', warn: true, tip };
        }
        return { text: `주문이 거부됨${why ? ` — ${why}` : ''}`, warn: true, tip };
      case 'CANCEL_SENT':
        if (takeProfit) return { text: '익절 주문 취소 요청이 나감 — 익절선은 남아 다음에 닿으면 다시 나감', warn: false, tip };
        return { text: '취소 요청이 나감 — 증권사의 답을 기다림', warn: false, tip };
      case 'ORDER_GONE':
        return { text: `정정 실패 — 원주문은 취소됐고 새 주문은 ${h.code === 'MODIFY_REPLACE_REFUSED' ? '나가지 못함' : '거부됨'}${why ? `(${why})` : ''}: 지금 이 주문은 없음`, warn: true, tip };
      case 'ORDER_STANDS':
        return { text: '정정 안 됨 — 증권사가 취소를 거부해 원주문이 그대로 남아 있음', warn: true, tip };
      case 'FILLED_NO_REPLACE':
        return { text: '취소 확인 전에 남은 수량이 체결됨 — 새 주문 없음', warn: false, tip };
      case 'NOT_ISSUED':
        // 손절 올림(STOP_RAISE)의 거부는 주문이 아니라 로트 적용의 거부 — cause = `코드: 설명`(STOP_NOT_ABOVE 등).
        if (h.code === 'HUMAN_STOP_REFUSED') return { text: `손절 올림이 거부됨 — ${codeWord(h.cause) ?? '거부'}`, warn: true, tip };
        if (h.code === 'HUMAN_TP_REFUSED') return { text: `익절선을 바꾸지 않음 — ${codeWord(h.cause) ?? '거부'}`, warn: true, tip };
        // 취소 · 정정을 관리가 처리하지 못함(쓰기 펜스 · 순번 소진 등 — de 10-15, 드묾): 주문이 아니라 그 명령이 안 됨.
        if (receipt.kind === 'ORDER_CANCEL' || receipt.kind === 'ORDER_MODIFY') {
          // 사람이 풀어야 하는 브레이크로 매수 정정이 취소 전에 거부된 경우도 같다(de 8c04bdf77 — HUMAN_ORDER_BLOCKED, 원주문 그대로).
          return { text: `러너가 ${receipt.kind === 'ORDER_CANCEL' ? '취소를' : '정정을'} 하지 못함 — ${codeWord(h.cause) ?? codeWord(h.code) ?? '거부'} · 주문은 그대로`, warn: true, tip };
        }
        return { text: `러너가 주문을 내지 않음 — ${codeWord(h.code) ?? '거부'}${codeWord(h.cause) ? ` · ${codeWord(h.cause)}` : ''}`, warn: true, tip };
      case 'ISSUED':
        return { text: '주문 나감 — 주문 기록은 아직 읽지 못함', warn: false, tip };
      case 'PROTECT_FILLED':
        return { text: '보호 매도 체결로 위임 종료', warn: false, tip };
      case 'PROTECT_RECONCILED':
        return { text: '증권사 대사로 보호 매도 확인 · 위임 종료', warn: false, tip };
      case 'PROTECT_EXPIRED':
        return { text: '보호 매도 위임이 기한 만료로 종료', warn: false, tip };
      case 'APPLIED': {
        // §9-3 U8 · U9: 주문 없이 로트에 적용 — 원인 `<전>-><후>` 은 원 가격, 서버가 시장 자릿수로 바꾼 값이 moved.
        const m = h.moved;
        const span = m && m.from && m.to ? ` ${m.from} → ${m.to}` : '';
        if (h.code === 'HUMAN_STOP_RAISED') return { text: `적용됨 — 손절${span || ' 올림'}`, warn: false, tip };
        if (h.code === 'HUMAN_TP_MOVED') {
          if (m && m.from === null && m.to) return { text: `익절선 정함 — ${m.to} · 러너가 이 선을 지켜본다`, warn: false, tip };
          return { text: `익절선 옮김${span ? ` —${span}` : ''} · 러너가 새 선을 지켜본다`, warn: false, tip };
        }
        if (h.code === 'TP_RETIRED') return { text: `익절선 해제됨${m?.from ? ` — 전 ${m.from}` : ''} · 러너가 더는 보지 않음`, warn: false, tip };
        return { text: `적용됨 — ${codeWord(h.code) ?? '러너가 로트에 적용'}`, warn: false, tip };
      }
      case 'ORDER_ENDED': {
        // de 10-15 HUMAN_ORDER_ENDED: 취소 · 정정이 아무것도 하지 않음 — 원인 머리로 그 까닭.
        const e = orderEndedOf(h.cause);
        const why =
          e.kind === 'STATE'
            ? `주문이 이미 끝남(${say('orderState', e.state)})`
            : e.kind === 'PENDING'
              ? '다른 명령이 이미 이 주문을 취소 · 정정하는 중'
              : e.kind === 'UNKNOWN'
                ? '러너 장부에 그런 주문이 없음'
                : `시스템이 이 주문을 거두는 중 — ${codeWord(e.reason) ?? '시스템 취소'}${receipt.kind === 'ORDER_MODIFY' ? ' · 정정은 거둔 주문을 다시 내지 않음' : ''}`;
        return { text: `하지 않음 — ${why}`, warn: true, tip };
      }
      case 'EXPIRED':
        // 기한(명령 유효 시간) 안에 러너가 손대지 못함 — 진입 · 추가는 나가지 않았고, 취소 · 정정은 요청되지 않았고, 손절은 그대로.
        return { text: '기한 안에 러너가 처리하지 못해 만료 — 아무것도 바뀌지 않음', warn: true, tip };
      case 'WAITING':
        if (receipt.kind === 'ORDER_MODIFY' && h.code !== 'MODIFY_REPLACE_REFUSED') {
          // 매수 정정이 스스로 풀리는 브레이크를 기다림 — 아직 취소를 내지 않아 원주문은 그대로(de 8c04bdf77).
          return {
            text: `정정 대기 — 아직 원주문을 취소하지 않음(그대로): ${codeWord(h.cause) ?? '브레이크'} 풀리기를 기다림 · 시한 안에 풀리지 않으면 정정하지 않음`,
            warn: false,
            tip,
          };
        }
        if (h.code === 'MODIFY_REPLACE_REFUSED') {
          // 정정의 새 주문이 스스로 풀리는 브레이크를 기다린다 — 원주문은 이미 취소됐다(de 10-15).
          const brake = innerCause(h.cause);
          return {
            text: `정정 대기 — 원주문은 취소됐고 새 주문이 ${(brake ? codeWord(brake) : null) ?? codeWord(h.cause) ?? '브레이크'} 풀리기를 기다림 · 시한 안에 풀리지 않으면 이 주문은 없어짐`,
            warn: true,
            tip,
          };
        }
        // 사람의 축소 · 청산(보호 위임)이 낸 매도가 거부되어 기다림(de e100ea4c4) — 원인 = `<세부>: <매도 주문 id>`, 그 매도가 order.
        if ((receipt.kind === 'REDUCE' || receipt.kind === 'EXIT') && o && o.side === 'SELL') {
          if (o.refusal_detail === 'OPPOSITE_BUY_KEPT') {
            return { text: '매도 대기 — 같은 종목에 사람이 낸(또는 출처를 적지 않은) 매수가 걸려 있어 거래처가 매도를 보내지 않음 · 그 매수를 취소하면 매도가 나감', warn: true, tip };
          }
          return { text: `매도 대기 — 매도가 거부됨(${codeWord(h.cause) ?? codeWord(h.code) ?? '거부'}) · 위임 시한 안에 풀리지 않으면 보호 위임이 끝남`, warn: true, tip };
        }
        // 러너가 이 주문을 붙잡고 스스로 풀리는 브레이크를 기다린다(de 930777669) — 시한 안에 풀리지 않으면 그 코드로 거부된다.
        return {
          text: `대기 — ${codeWord(h.cause) ?? '브레이크가 풀리기를 기다림'}${h.code ? ` · 시한 안에 풀리지 않으면 ${codeWord(h.code) ?? '거부'}` : ''}`,
          warn: false,
          tip,
        };
    }
  }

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
  {#if receipt.handoff}
    {@const h = handoffLine(receipt.handoff)}
    {@const budget = receipt.handoff.risk_budget}
    {@const kept = receipt.handoff.kept_buys}
    <p class="line" class:refused={h.warn}><span use:tip={h.tip}>러너 — {h.text}</span>{#if receipt.handoff.resolved_at} · {kstStamp(receipt.handoff.resolved_at, now.ms)}{:else if receipt.handoff.since} · {kstStamp(receipt.handoff.since, now.ms)}부터{/if}</p>
    {#if budget}
      <p class="line">
        위험 예산 {budget.from} → {budget.to} — 사람의 추가 매수가 이 로트의 1R 을 늘림{#if budget.settled && budget.requested}
          (요청 {budget.requested} — 사지 못한 수량의 위험은 돌려받음){/if}
      </p>
    {/if}
    {#if receipt.handoff.order?.refusal_detail === 'OPPOSITE_BUY_KEPT'}
      {#if kept === null}
        <p class="line">걸린 매수 — {receipt.handoff.kept_buys_blank_reason ?? '읽지 못함'}</p>
      {:else if kept.length === 0}
        <p class="line">걸린 매수 — 지금은 없음(끝났으면 다시 매도할 수 있음)</p>
      {:else}
        {#each kept as b (b.intent_id)}
          <p class="line" use:tip={b.intent_id}>
            걸린 매수 — {b.human ? '사람이 낸 주문' : '시스템 · 출처를 적지 않은 주문'} · {b.limit_price ? `지정가 ${b.limit_price}` : '시장가'} · {b.filled}/{b.qty}주 체결{b.cancelling ? ' · 취소 중' : !b.working ? '' : b.human ? ' · 주문 창의 미체결 목록에서 취소' : ' · 사람 명령으로는 취소할 수 없는 주문 — 증권사 앱에서 취소하거나 끝나기를 기다림'}
          </p>
        {/each}
      {/if}
    {/if}
  {/if}
  {#if note && resting}<p class="line note">{note}</p>{/if}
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

  .note {
    color: var(--warn);
  }

  .line {
    overflow-wrap: anywhere;
  }

  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-12);
  }
</style>
