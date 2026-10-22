<script lang="ts">
  /**
   * 자동매매 스위치(정민님 2026-10-21) — 주문 계좌(모의 · 실거래) 하나에 컨트롤 하나: 자동매매 ON / OFF.
   * - 상태와 까닭은 서버 값에서 고른다(`autoSwitch.ts`): 킬 · 일시정지 = 러너 제어 판독(`ui.human_command.v1` 계좌 줄), 실거래 승인 =
   *   집행의 판독(`ui.runtime_live_accounts.v1`), 하루 손실 한도 = 러너 관측의 사유 문장(`ui.runtime_observations.v1`).
   * - OFF = 한 번 누름(위험 축소, 정해진 사유). ON = 밀어서 확정 — 킬 해제 → (실거래 켜기) → 재개를 차례로 보낸다. 실거래 계좌의 ON 은
   *   사유를 직접 적고 1회 · 하루 상한을 보인 뒤에만.
   * - 보낼 수 있나는 단계마다 서버 판정(`allowed`)만 본다. 데스크는 킬을 걸지 않는다(킬 = 러너 · stockctl).
   */
  import { onDestroy } from 'svelte';
  import { reasonText } from '../blank';
  import { commandDesk } from '../data/commands.svelte';
  import { observationsDesk } from '../data/observations.svelte';
  import { say } from '../glossary';
  import { approvalOf } from '../pages/auto/live';
  import { liveAccounts } from '../pages/auto/liveAccounts.svelte';
  import { MARKET_WORD, moneyText } from '../pages/auto/view';
  import type { SwitchKind } from '../data/commands';
  import { holdOf, offStep, onSteps, switchView, type LiveApproval } from './autoSwitch';
  import CommandReceipt from './CommandReceipt.svelte';
  import SlideConfirm from './SlideConfirm.svelte';
  import { SwitchRun } from './switchRun.svelte';
  import { tip } from './tooltip.svelte';

  let { accountId, showMarket = false }: { accountId: string; showMarket?: boolean } = $props();

  const OFF_REASON = '자동매매 OFF — 데스크 스위치';
  const ON_REASON = '자동매매 ON — 데스크 스위치';
  const LANE_WORD = { PAPER: '모의', LIVE: '실거래' } as const;

  const cs = $derived(commandDesk.state);
  const data = $derived(cs.kind === 'ready' ? cs.env.data : cs.kind === 'error' ? (cs.env?.data ?? null) : null);
  const acct = $derived(data?.order_accounts.find((o) => o.account_id === accountId) ?? null);
  // 값(문자열)으로 좁혀 둔다 — 3초마다 새 봉투가 와도 아래 효과가 다시 돌지 않게.
  const market = $derived(acct?.market ?? null);
  const lane = $derived(acct?.lane ?? null);

  $effect(() => commandDesk.demand(`switch-${accountId}`));
  $effect(() => {
    if (market) return observationsDesk.demand(`switch-${accountId}`, market);
  });
  $effect(() => {
    if (lane === 'LIVE') return liveAccounts.demand(`switch-${accountId}`);
  });

  const obs = $derived(market ? observationsDesk.slots[market] : null);
  const liveAcct = $derived(lane === 'LIVE' ? (liveAccounts.model?.data.accounts.find((a) => a.account_id === accountId) ?? null) : null);
  const approval = $derived<LiveApproval>(lane === 'LIVE' ? (liveAcct ? approvalOf(liveAcct) : 'NOT_REPORTED') : null);
  const receipts = $derived([...(data?.recent ?? []), ...commandDesk.session]);
  const hold = $derived(holdOf(accountId, obs?.data?.now?.accounts ?? null, receipts));
  const holdRead = $derived(!!obs?.data?.now?.accounts);
  const view = $derived(acct ? switchView(acct, approval, hold, holdRead) : null);
  // ON 을 보일 때: 꺼짐, 또는 한도 정지를 아직 모름(재개는 정지가 없어도 받는다).
  const canOn = $derived(view?.on === false || view?.unread === true);

  let run = $state.raw<SwitchRun | null>(null);
  let arming = $state(false);
  let reason = $state('');
  onDestroy(() => run?.dispose());

  /** 첫 단계의 서버 판정(뒤 단계는 보낼 때 다시 본다). */
  function rowOf(kind: string): { allowed: boolean; why: string | null } {
    if (cs.kind === 'off') return { allowed: false, why: cs.reason };
    if (!data) return { allowed: false, why: cs.kind === 'error' ? `운영 명령 상태를 받지 못함 — ${cs.error.code} ${cs.error.message}` : '명령 표면을 아직 읽지 못함' };
    if (!acct) return { allowed: false, why: data.order_accounts_blank_reason ?? `주문 계좌 ${accountId} 가 명령 표면에 없음` };
    const row = acct.commands.find((c) => c.kind === kind);
    if (!row) return { allowed: false, why: acct.commands_blank_reason ?? '이 계좌 줄에 이 명령이 없음' };
    if (!row.allowed) return { allowed: false, why: `${say('commandBlock', row.block, '보낼 수 없음')} — ${reasonText(row.blank_reason)}` };
    if (data.csrf_token === null) return { allowed: false, why: reasonText(data.blank_reason) };
    return { allowed: cs.kind === 'ready', why: cs.kind === 'ready' ? null : '명령 표면 최신 판독 실패 — 다시 읽는 중' };
  }

  const steps = $derived(acct ? onSteps(acct, approval, hold, holdRead) : []);
  const offGate = $derived(acct ? rowOf(offStep(acct)) : rowOf('PAUSE_NEW_RISK'));
  const onGate = $derived.by(() => {
    if (lane === 'LIVE' && !liveAccounts.model)
      return { allowed: false, why: liveAccounts.error ? `실거래 계좌 상태를 읽지 못함 — ${liveAccounts.error.message}` : '실거래 계좌 상태를 아직 읽지 못함' };
    return steps.length ? rowOf(steps[0]) : { allowed: false, why: '보낼 단계 없음' };
  });
  const busy = $derived(run?.inFlight ?? false);

  function start(kinds: readonly SwitchKind[], why: string): void {
    run?.dispose();
    const next = new SwitchRun(accountId, kinds, why);
    run = next;
    void next.run();
  }

  function off(): void {
    if (!acct || !offGate.allowed || busy) return;
    arming = false;
    start([offStep(acct)], OFF_REASON);
  }

  function arm(): void {
    if (!onGate.allowed || busy) return;
    arming = !arming;
    reason = '';
    if (arming) run = null;
  }

  const onReason = $derived(lane === 'LIVE' ? reason.trim() : ON_REASON);
  const reasonMax = $derived(data?.limits.reason_max_chars ?? 500);
</script>

<div class="sw" class:on={view?.on === true} data-account={accountId}>
  <div class="line">
    <span class="who">
      <b>{showMarket && market ? `${MARKET_WORD[market]} ` : ''}{lane ? LANE_WORD[lane] : '계좌'}</b>
      <span class="mono">{accountId}</span>
    </span>
    <span class="state" class:warn={view?.on === null}>자동매매 {view === null ? '—' : view.on === null ? (view.unread ? '확인 중' : '판독 불가') : view.on ? 'ON' : 'OFF'}</span>
    {#if view && view.why.length}
      <span class="why" use:tip={hold ? hold.detail : null}>{view.why.join(' · ')}</span>
    {/if}
    {#if view?.on === true || (view?.unread === true && view.on === null)}
      <button type="button" class="btn" aria-disabled={!offGate.allowed || busy} use:tip={offGate.why} onclick={off}>OFF</button>
    {/if}
    {#if canOn}
      <button type="button" class="btn primary" aria-disabled={!onGate.allowed || busy} aria-expanded={arming} use:tip={onGate.why} onclick={arm}>ON</button>
    {/if}
  </div>
  {#if !acct && !view}
    <p class="note">{rowOf('PAUSE_NEW_RISK').why}</p>
  {:else if view?.on === true && !offGate.allowed && offGate.why}
    <p class="note">OFF — {offGate.why}</p>
  {:else if canOn && !onGate.allowed && onGate.why && !busy}
    <p class="note">ON — {onGate.why}</p>
  {/if}
  {#if obs?.error}
    <p class="note">러너 관측을 읽지 못함 — 하루 손실 한도 정지 여부를 이 줄에 싣지 못함 ({obs.error.message})</p>
  {/if}

  {#if arming && canOn}
    <div class="arm">
      <p class="dim">보낼 순서 — {steps.map((k) => say('humanCommand', k)).join(' → ')}</p>
      {#if lane === 'LIVE' && liveAcct}
        <p class="dim tnum">1회 상한 {moneyText(liveAcct.order_notional_cap, liveAcct.currency)} · 하루 상한 {moneyText(liveAcct.daily_new_risk_cap, liveAcct.currency)} · 끌 때까지 유지(재시작 포함)</p>
        <label class="reason"><span>사유 <em>(필수)</em></span><textarea bind:value={reason} rows="2" maxlength={reasonMax}></textarea></label>
      {/if}
      <SlideConfirm
        label={`${accountId} 자동매매 ON`}
        enabled={(onGate.allowed && onReason.length > 0 && !busy) || !!run}
        server={run?.server ?? null}
        onfire={() => start(steps, onReason)}
      />
    </div>
  {/if}

  {#if run}
    {#if run.steps.length > 1}
      <ol class="steps" aria-label="보낸 순서">
        {#each run.steps as kind, i (`${kind}-${i}`)}
          {@const send = run.sends[i]}
          <li class:cur={run.inFlight && run.index === i}>
            {say('humanCommand', kind)} — {send ? (send.server ? say('commandPhase', send.server) : '보내는 중') : run.failed && run.failed.index - 1 <= i ? '보내지 않음' : '대기'}
          </li>
        {/each}
      </ol>
    {/if}
    {#if run.failed}
      <p class="fail">{run.failed.index}단계 {say('humanCommand', run.failed.kind)} 에서 멈춤 — {run.failed.why}</p>
    {/if}
    {#each run.sends as send (send.commandId)}
      {#if send.receipt && (run.failed || run.steps.length === 1)}<CommandReceipt receipt={send.receipt} />{/if}
    {/each}
  {/if}
</div>

<style>
  .sw {
    display: grid;
    gap: 4px;
    min-width: 0;
  }

  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 12px;
    font-size: var(--fs-13);
  }

  .who {
    display: inline-flex;
    gap: 6px;
    align-items: baseline;
    color: var(--ink);
  }

  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .state {
    font-weight: 600;
    color: var(--ink2);
  }

  .on .state {
    color: var(--ink);
  }

  .state.warn,
  .fail {
    color: var(--ink);
  }

  .why,
  .note,
  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .why {
    color: var(--ink2);
  }

  .fail {
    font-size: var(--fs-12);
    overflow-wrap: anywhere;
  }

  .btn {
    min-height: 26px;
    padding: 0 12px;
    border: 1px solid var(--line2);
    border-radius: var(--r-ctl);
    color: var(--ink);
    font-size: 12.5px;
  }

  .btn.primary {
    background: var(--s3);
  }

  .btn:hover:not([aria-disabled='true']) {
    background: var(--s2);
  }

  .btn[aria-disabled='true'] {
    color: var(--ink3);
    border-style: dashed;
    cursor: not-allowed;
  }

  .arm {
    display: grid;
    gap: 6px;
    max-width: 520px;
  }

  .reason {
    display: grid;
    gap: 4px;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .reason em {
    font-style: normal;
    color: var(--ink);
  }

  textarea {
    width: 100%;
    padding: 6px 8px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    background: var(--s2);
    color: var(--ink);
    font: inherit;
    font-size: var(--fs-13);
    resize: vertical;
  }

  .steps {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 14px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .steps li.cur {
    color: var(--ink);
  }
</style>
