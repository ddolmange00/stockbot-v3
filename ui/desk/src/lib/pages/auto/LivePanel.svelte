<script lang="ts">
  /**
   * 실거래 계좌 켜기 패널(STAGE-BOUNDARIES §9-6 ③ · 명세 "실거래 ON 패널") — 자동매매 페이지 맨 위, 선언된 실거래(토스) 계좌마다 한 줄:
   * 계좌 · 시장 · 켜짐/꺼짐과 그 시각(꺼진 것으로 읽히는 까닭이 있으면 그 말) · 켜기 전제 조건 n/15(거래처를 여는 아홉 단계 + 켜기 차단
   * 여섯) · [켜기] 또는 [끄기]. 펼치면 전제 조건과 거래처 상태, 운영자에게 넘긴 주문 · 운영자 알림 · 증권사에 남은 매수 · 예비 손절 기록.
   * - 실거래 집행이 매수를 남긴 채 강제로 멈췄으면 그 기록을 맨 위에 경고로(다음 기동이 한 번 알리고 치울 때까지).
   * - 계좌 줄 아래 그 계좌의 장부(LiveBook — 보유 · 주문 · 체결 · 손익, 러너 장부 · 실거래 집행 · 토스를 나란히, §9-6 ②③⑤).
   *
   * - 값은 모두 서버 것: 켜짐 · 꺼짐 = 실거래 집행이 읽은 승인(`ui.runtime_live_accounts.v1`), 전제 조건 = 집행이 적은 차단 목록,
   *   보낼 수 있나 = 명령 표면의 계좌 줄(`ui.human_command.v1` order_accounts — 서버 `allowed`). 화면은 판정하지 않는다.
   * - 켜기 = 실거래 켜기 명령(위험 증가: 화면의 revision 이 지금과 같아야 하고, 다섯 증거가 원장에 남는다) · 밀어서 확정.
   * - 끄기 = 실거래 끄기 명령(위험 축소 — revision 이 바뀌어도 통과) · 버튼 한 번. 신규 위험만 멈추고 보유의 보호 매도는 계속된다.
   * - 선언된 실거래 계좌가 없으면 한 줄만(실거래 계좌 미선언 — 원인).
   */
  import { onDestroy } from 'svelte';
  import { commandDesk } from '../../data/commands.svelte';
  import { newCommandId, type OrderAccount } from '../../data/commands';
  import { requestJson, type RequestError } from '../../data/http';
  import { kstStamp } from '../../format';
  import { reasonText } from '../../blank';
  import { conditionView, reasonTerm } from '../../reasons.svelte';
  import CommandReceipt from '../../shell/CommandReceipt.svelte';
  import { CommandSend } from '../../shell/commandSend.svelte';
  import SlideConfirm from '../../shell/SlideConfirm.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import {
    WORKING_BUY_WORD,
    approvalOf,
    backupOutcomeLine,
    backupRestoreText,
    backupRestoreTip,
    blockedPrerequisites,
    escalationParts,
    liveAccountsPath,
    parseLiveAccountsModel,
    type LiveAccount,
    type LiveAccountsEnvelope,
  } from './live';
  import LiveBook from './LiveBook.svelte';
  import Section from './Section.svelte';
  import { MARKET_WORD, moneyText } from './view';

  /** 집행은 30초마다 상태를 다시 쓴다 — 그 박자로 다시 읽는다. */
  const POLL_MS = 30_000;
  const OFF_REASON = '실거래 끄기 — 자동매매 켜기 패널에서';

  let model = $state.raw<LiveAccountsEnvelope | null>(null);
  let error = $state.raw<RequestError | null>(null);
  let open = $state<string | null>(null);
  /** 켜기 확인을 연 계좌(사유 입력 · 밀어서 확정). */
  let arming = $state<string | null>(null);
  let reason = $state('');
  /** 보낸 명령(계좌마다 하나 — 다시 열면 새 id). */
  let sends = $state.raw<Record<string, { kind: 'LIVE_ENABLE' | 'LIVE_DISABLE'; send: CommandSend }>>({});

  /** 앞 요청이 끝나기 전에는 다시 묻지 않는다 · 숨은 탭은 묻지 않는다(첫 읽기 제외). */
  // 반응 상태가 아닌 일반 변수 — $effect 안의 load 가 읽어도 효과를 다시 돌리지 않는다.
  let loading = false;
  let loaded = false;

  function load(): void {
    if (loading || (loaded && document.visibilityState === 'hidden')) return;
    loading = true;
    void requestJson(liveAccountsPath(), { method: 'GET' }, parseLiveAccountsModel).then((got) => {
      loading = false;
      if (got.ok) {
        loaded = true;
        model = got.value;
        error = null;
      } else error = got.error;
    });
  }

  $effect(() => {
    load();
    const timer = setInterval(load, POLL_MS);
    return () => clearInterval(timer);
  });
  $effect(() => commandDesk.demand('auto-live'));
  onDestroy(() => Object.values(sends).forEach((s) => s.send.dispose()));

  const data = $derived(model?.data ?? null);
  const cmd = $derived(commandDesk.state.kind === 'ready' ? commandDesk.state.env.data : null);

  function orderAccount(a: LiveAccount): OrderAccount | null {
    return cmd?.order_accounts.find((o) => o.lane === 'LIVE' && o.account_id === a.account_id) ?? null;
  }

  /** 계좌 줄의 명령 칸(서버 판정 그대로) — 없으면 그 까닭. */
  function commandOf(a: LiveAccount, kind: 'LIVE_ENABLE' | 'LIVE_DISABLE'): { allowed: boolean; why: string | null } {
    const o = orderAccount(a);
    if (commandDesk.state.kind === 'off') return { allowed: false, why: commandDesk.state.reason };
    if (!cmd) return { allowed: false, why: '명령 표면을 아직 읽지 못함' };
    if (!o) return { allowed: false, why: cmd.order_accounts_blank_reason ?? '러너 명령 통로가 이 실거래 계좌를 받지 않음' };
    const row = o.commands.find((c) => c.kind === kind);
    if (!row) return { allowed: false, why: o.commands_blank_reason ?? '이 명령을 지금 내놓지 않음' };
    if (!row.allowed) return { allowed: false, why: blockWord(row.blank_reason) };
    if (o.revision === null && kind === 'LIVE_ENABLE') return { allowed: false, why: `현재 revision 값 없음 — ${reasonText(o.revision_blank_reason)}` };
    return { allowed: cmd.csrf_token !== null, why: cmd.csrf_token === null ? reasonText(cmd.blank_reason) : null };
  }

  /**
   * 서버 막힘 사유 — 켜기가 막힌 까닭이 런타임 켜기 거부와 같은 `코드: 설명`(실거래 집행 상태 파일을 거부 전용으로 읽은 것)이면 사전 말로,
   * 그 밖의 서버 문장은 그대로.
   */
  function blockWord(blank: string | null): string {
    if (!blank) return reasonText(blank);
    const view = conditionView(blank, ['exec']);
    return view.known ? view.text : blank;
  }

  function prereqWord(code: string): string {
    return reasonTerm({ code }, ['exec']).text;
  }

  /** 집행이 `코드: 설명` 으로 적은 한 줄(운영자 알림 · 넘긴 까닭) — 사전에 있으면 사전 말, 설명은 툴팁. 없으면 원문. */
  function lineWord(line: string): { text: string; tip: string } {
    const view = conditionView(line, ['exec']);
    return view.known ? { text: view.text, tip: view.tip } : { text: line, tip: line };
  }

  /** 취소가 나가 있는 매수 — 종료 절차 · 끄기 · 정지가 이 취소를 기다린다. */
  function cancelling(a: LiveAccount): number {
    return (a.working_buys ?? []).filter((b) => b.cancel_sent).length;
  }

  /** 취소가 나가 있는 익절 주문(안전 감사 6차 — 종료 절차 · 정지가 이것도 기다린다). */
  function touchCancelling(a: LiveAccount): number {
    return (a.working_touch_orders ?? []).filter((t) => t.cancel_sent).length;
  }

  const STATE_WORD = { MET: '충족', BLOCKED: '막힘', NOT_JUDGED: '판정 안 됨' } as const;
  const APPROVAL_WORD = { ON: '켜짐', OFF: '꺼짐', UNREADABLE: '승인 기록을 읽지 못함 — 꺼진 것으로 다룸', NOT_REPORTED: '집행이 아직 이 계좌를 적지 않음' } as const;

  function arm(a: LiveAccount): void {
    arming = arming === a.account_id ? null : a.account_id;
    reason = '';
    // 새로 여는 켜기는 새 명령 — 앞서 끝난 명령의 영수증은 명령 기록에 남는다.
    const { [a.account_id]: done, ...rest } = sends;
    if (done) {
      done.send.dispose();
      sends = rest;
    }
  }

  /** 보낸 뒤 아직 끝나지 않았나(영수증이 끝났거나 보내기 전에 거절됐으면 끝). */
  function inFlight(s: { send: CommandSend } | undefined): boolean {
    return !!s && s.send.fired && !s.send.refused && !s.send.receipt?.settled;
  }

  function fire(a: LiveAccount, kind: 'LIVE_ENABLE' | 'LIVE_DISABLE', why: string): void {
    const o = orderAccount(a);
    const token = cmd?.csrf_token ?? null;
    if (!o || !token || !cmd) return;
    // 끄기는 위험 축소 — revision 을 모르면 0 을 싣고 원장이 차이를 기록한다(운영 명령과 같은 규칙).
    const revision = o.revision ?? (kind === 'LIVE_DISABLE' ? 0 : null);
    if (revision === null) return;
    const send = new CommandSend(newCommandId(cmd.limits.id_prefix, Date.now(), Math.random));
    sends = { ...sends, [a.account_id]: { kind, send } };
    void send.send(token, { command_id: send.commandId, kind, target: o.target, expected_revision: revision, reason: why });
  }
</script>

{#if data && data.status === 'NOT_DECLARED'}
  <p class="quiet">실거래 계좌 — {reasonText(data.blank_reason)}</p>
{:else if data || error}
  <Section
    dense
    id="live-accounts"
    title="실거래 계좌"
    meta={error
      ? { tone: 'warn', text: `실거래 계좌 상태를 읽지 못함 — ${error.message}` }
      : data && data.accounts.length === 0
        ? { tone: 'muted', text: reasonText(data.blank_reason) }
        : null}
  >
    {#if data}
      {#if data.forced_stop}
        {@const fs = data.forced_stop}
        <p class="warn">
          실거래 집행이 증권사에 주문을 남긴 채 강제로 멈춤{#if fs.forced_at} · {kstStamp(fs.forced_at)}{/if}{#if fs.forced_by} · {fs.forced_by}{/if} —
          {#if fs.working_buys}남았을 수 있는 매수 {fs.working_buys.length}건{#if fs.working_buys.length}({fs.working_buys.map((b) => b.order_id ?? b.intent_id).join(', ')}){/if}{:else}남은 매수를 읽지 못함{#if fs.unknown_reason} — {fs.unknown_reason}{/if}{/if}
          · {#if fs.working_touch_orders}남았을 수 있는 익절 주문 {fs.working_touch_orders.length}건{#if fs.working_touch_orders.length}({fs.working_touch_orders.map((t) => t.order_id ?? t.intent_id).join(', ')}) — 그 로트의 예비 손절이 줄어 있음{/if}{:else}남은 익절 주문을 읽지 못함{#if fs.touch_unknown_reason} — {fs.touch_unknown_reason}{/if}{/if}{#if fs.backup_restore_pending && fs.backup_restore_pending.length}
            · 예비 손절을 다시 걸지 못한 종목 <span use:tip={backupRestoreTip(fs.backup_restore_pending)}>{fs.backup_restore_pending.map(backupRestoreText).join(', ')}</span> — 다음 기동까지 그 로트에 예비 손절이 없거나 줄어 있음{/if}.
          증권사 화면에서 확인한다. 다음 기동이 한 번 알리고 이 기록을 치운다.
        </p>
      {/if}
      {#each data.declaration_defects as defect (defect)}<p class="warn">{defect}</p>{/each}
      <ul class="rows">
        {#each data.accounts as a (a.account_id)}
          {@const approval = approvalOf(a)}
          {@const blocked = blockedPrerequisites(a)}
          {@const met = a.prerequisites.filter((p) => p.state === 'MET').length}
          {@const enable = commandOf(a, 'LIVE_ENABLE')}
          {@const disable = commandOf(a, 'LIVE_DISABLE')}
          {@const sent = sends[a.account_id]}
          {@const enabling = sent?.kind === 'LIVE_ENABLE' ? sent : undefined}
          {@const disabling = sent?.kind === 'LIVE_DISABLE' ? sent : undefined}
          <li class:on={approval === 'ON'}>
            <div class="line">
              <button type="button" class="name" aria-expanded={open === a.account_id} aria-label="{a.account_id} 선결 · 장부 {open === a.account_id ? '접기' : '펼치기'}" onclick={() => (open = open === a.account_id ? null : a.account_id)}>
                <svg class="chev" class:on={open === a.account_id} width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" aria-hidden="true"><path d="M9 6l6 6-6 6" /></svg>
                <strong>{MARKET_WORD[a.market]} 실거래</strong> <span class="mono id">{a.account_id}</span>
              </button>
              <span class="state" class:warn={approval === 'UNREADABLE'} class:st-on={approval === 'ON'} use:tip={a.approval_command_id ? `명령 ${a.approval_command_id}` : null}>
                {APPROVAL_WORD[approval]}{#if a.approval_since} · {kstStamp(a.approval_since)}부터{/if}{#if a.approval_reason_code}<span class="warn"> · {prereqWord(a.approval_reason_code)}</span>{/if}
              </span>
              <span class="pre" class:warn={blocked.length > 0}>선결 <span class="mono">{met}/{a.prerequisites.length}</span></span>
              {#if blocked.length > 0}<span class="left" use:tip={blocked.map((p) => prereqWord(p.code)).join(' · ')}>남은 선결 · {blocked.slice(0, 3).map((p) => prereqWord(p.code)).join(' · ')}{blocked.length > 3 ? ` 외 ${blocked.length - 3}` : ''}</span>{/if}
              {#if approval === 'ON'}
                <button type="button" class="btn brake" aria-disabled={!disable.allowed || inFlight(disabling)} use:tip={disable.why} onclick={() => { if (disable.allowed && !inFlight(disabling)) fire(a, 'LIVE_DISABLE', OFF_REASON); }}>끄기</button>
              {:else}
                <button type="button" class="btn" aria-disabled={!enable.allowed} aria-expanded={arming === a.account_id} use:tip={enable.why} onclick={() => { if (enable.allowed) arm(a); }}><span class="sw" aria-hidden="true"><span></span></span>밀어서 켜기</button>
              {/if}
            </div>
            {#if !enable.allowed && approval !== 'ON' && enable.why}<p class="why">켜기 — {enable.why}</p>{/if}
            {#if a.freshness === 'STALE' && a.freshness_reason}<p class="warn">{a.freshness_reason}</p>{/if}
            {#if cancelling(a) > 0}<p class="warn">매수 {cancelling(a)}건 취소 중 — 종료 절차 · 정지가 이 취소를 기다린다</p>{/if}
            {#if a.manual_intervention && a.manual_intervention.length > 0}<p class="warn">운영자에게 넘긴 주문 {a.manual_intervention.length}건 — 실거래 집행을 다시 기동하기 전까지 새 켜기를 막는다(이미 켜진 것은 그대로)</p>{/if}
            {#if !a.reported && a.blank_reason}<p class="why">{a.blank_reason}</p>{/if}
            <LiveBook accountId={a.account_id} currency={a.currency} />

            {#if arming === a.account_id && approval !== 'ON'}
              <div class="arm">
                <p class="dim tnum">1회 상한 {moneyText(a.order_notional_cap, a.currency)} · 하루 상한 {moneyText(a.daily_new_risk_cap, a.currency)} · 끌 때까지 유지(재시작 포함)</p>
                <label class="reason"><span>사유 <em>(필수)</em></span><textarea bind:value={reason} rows="2" maxlength={cmd?.limits.reason_max_chars ?? 500}></textarea></label>
                <SlideConfirm
                  label={`${a.account_id} 실거래 자동매매 켜기`}
                  enabled={(enable.allowed && reason.trim().length > 0) || !!enabling}
                  server={enabling?.send.server ?? null}
                  onfire={() => fire(a, 'LIVE_ENABLE', reason.trim())}
                />
              </div>
            {/if}
            {#if sent}
              {#if sent.send.refused}<p class="why">보내지 않음 — {reasonTerm({ code: sent.send.refused.code }, ['desk', 'ops']).text}</p>{/if}
              {#if sent.send.unknown}<p class="why">결과 미확정 — 영수증 확인 {sent.send.unknown === 'checking' ? '중' : '불가 — 명령 기록에서 다시 확인'}</p>{/if}
              {#if sent.send.receipt}<CommandReceipt receipt={sent.send.receipt} />{/if}
            {/if}

            {#if open === a.account_id}
              <ol class="pres" aria-label="켜기 전제 조건">
                {#each a.prerequisites as p (p.code)}
                  <li class={p.state.toLowerCase()}>
                    <span class="mark">{STATE_WORD[p.state]}</span>
                    <span>{prereqWord(p.code)}</span>
                    {#if p.blank_reason}<span class="dim">{p.blank_reason}</span>{/if}
                  </li>
                {/each}
              </ol>
              <dl class="facts">
                <div><dt>거래처</dt><dd>{a.venue_state === 'ENABLED' ? '열림' : a.venue_state === 'DISABLED' ? `열리지 않음 — ${a.reason_code ? reasonTerm({ code: a.reason_code }, ['exec']).text : reasonText(a.reasons.reason_code)}` : reasonText(a.reasons.venue_state)}</dd></div>
                <div><dt>신규 위험</dt><dd>{a.new_risk_ready === true ? '보낼 수 있음' : a.new_risk_ready === false ? '지금은 보내지 않음' : reasonText(a.reasons.new_risk_ready)}{#if a.degraded && a.degraded.length > 0}<span class="dim" use:tip={a.degraded.join(' · ')}> · 까닭 {a.degraded.length}건</span>{/if}</dd></div>
                <div><dt>주문가능현금</dt><dd>{a.broker_cash?.orderable_cash ? moneyText(a.broker_cash.orderable_cash, a.currency) : reasonText(a.broker_cash_blank_reason)}</dd></div>
                <div><dt>주문 연결</dt><dd>{a.channel_connected === true ? '연결됨' : a.channel_connected === false ? '끊김' : reasonText(a.reasons.channel_connected)}</dd></div>
                <div><dt>예비 손절</dt><dd>{a.backup_stops === null ? reasonText(a.reasons.backup_stops) : `${a.backup_stops}건`}</dd></div>
                {#if a.manual_intervention && a.manual_intervention.length > 0}<div><dt>운영자에게 넘김</dt><dd class="warn">{a.manual_intervention.length}건</dd></div>{/if}
                <div><dt>증권사 매수</dt><dd>{a.working_buys === null ? reasonText(a.reasons.working_buys) : a.working_buys.length === 0 ? '남은 매수 없음' : `${a.working_buys.length}건${cancelling(a) > 0 ? ` · 취소 중 ${cancelling(a)}건` : ''}`}</dd></div>
                <div><dt>증권사 익절 주문</dt><dd>{a.working_touch_orders === null ? reasonText(a.reasons.working_touch_orders) : a.working_touch_orders.length === 0 ? '남은 익절 주문 없음' : `${a.working_touch_orders.length}건 — 그 로트의 예비 손절이 줄어 있음${touchCancelling(a) > 0 ? ` · 취소 중 ${touchCancelling(a)}건` : ''}`}</dd></div>
                {#if a.backup_restore_pending && a.backup_restore_pending.length > 0}<div><dt>예비 손절 복원 대기</dt><dd class="warn" use:tip={backupRestoreTip(a.backup_restore_pending)}>{a.backup_restore_pending.map(backupRestoreText).join(', ')} — 익절 주문이 끝나 예비 손절을 다시 거는 중</dd></div>{/if}
              </dl>
              {#if a.manual_intervention && a.manual_intervention.length > 0}
                <ul class="items" aria-label="운영자에게 넘긴 주문">
                  {#each a.manual_intervention as line (line)}
                    {@const parts = escalationParts(line)}
                    {@const w = lineWord(parts.rest)}
                    <li class="warn"><span use:tip={w.tip}>{w.text}</span>{#if parts.intent}<span class="dim mono"> · {parts.intent}</span>{/if}</li>
                  {/each}
                </ul>
              {/if}
              {#if a.operator_notices === null}
                <p class="dim">운영자 알림 — {reasonText(a.reasons.operator_notices)}</p>
              {:else if a.operator_notices.length > 0}
                <ul class="items" aria-label="운영자 알림(아무것도 막지 않음)">
                  {#each a.operator_notices as line (line)}
                    {@const w = lineWord(line)}
                    <li><span use:tip={w.tip}>알림 · {w.text}</span></li>
                  {/each}
                </ul>
              {/if}
              {#if a.working_buys && a.working_buys.length > 0}
                <ul class="items" aria-label="증권사에 남았을 수 있는 매수">
                  {#each a.working_buys as b (b.intent_id)}
                    <li class:warn={b.cancel_sent}><span class="mono">{b.order_id ?? b.intent_id}</span> · {WORKING_BUY_WORD[b.state] ?? '집행이 새로 적은 상태'}{b.cancel_sent ? ' · 취소 나감' : ''}</li>
                  {/each}
                </ul>
              {/if}
              {#if a.working_touch_orders && a.working_touch_orders.length > 0}
                <ul class="items" aria-label="증권사에 남았을 수 있는 익절 주문">
                  {#each a.working_touch_orders as t (t.intent_id)}
                    <li class:warn={t.cancel_sent}>익절 주문 · <span class="mono">{t.order_id ?? t.intent_id}</span> · {WORKING_BUY_WORD[t.state] ?? '집행이 새로 적은 상태'}{t.cancel_sent ? ' · 취소 나감' : ''}</li>
                  {/each}
                </ul>
              {/if}
              {#if a.backup_outcomes && a.backup_outcomes.length > 0}
                <ul class="items" aria-label="예비 손절 최근 기록(새것부터)">
                  {#each [...a.backup_outcomes].reverse() as o, i (i)}
                    {@const l = backupOutcomeLine(o)}
                    {@const failed = o.outcome === 'FAILED' && o.detail.reason ? conditionView(o.detail.reason, ['exec']) : null}
                    <li class:warn={o.outcome === 'VANISHED' || o.outcome === 'SOLD_OUTSIDE_BOOK' || o.outcome === 'FAILED'}>
                      <span use:tip={!l.known ? `집행 원문 ${o.outcome}` : failed && !failed.known ? `실패 까닭 원문 ${o.detail.reason}` : null}>예비 손절 · {l.text}</span>{#if failed?.known}<span class="dim" use:tip={failed.tip}> — {failed.text}</span>{/if}
                    </li>
                  {/each}
                </ul>
              {/if}
              {#each data.gaps as g (g.field)}<p class="dim">{g.reason}</p>{/each}
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  </Section>
{/if}

<style>
  .quiet {
    margin: 0 0 var(--sp-12);
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .rows {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
  }

  .rows > li {
    padding: 4px 0;
    border-bottom: 1px solid var(--line);
  }

  .rows > li:first-child {
    border-top: 1px solid var(--line);
  }

  .rows > li.on .state {
    color: var(--warn);
    font-weight: 600;
  }

  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 16px;
    min-height: 36px;
    font-size: var(--fs-13);
  }

  .name {
    all: unset;
    display: inline-flex;
    align-items: center;
    gap: 8px;
    min-width: 13em;
    cursor: pointer;
    color: var(--ink);
  }

  .chev {
    color: var(--ink3);
    transition: transform var(--dur-hover) var(--ease);
  }

  .chev.on {
    transform: rotate(90deg);
  }

  .id {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .left {
    min-width: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .state::before {
    content: '';
    display: inline-block;
    width: 7px;
    height: 7px;
    margin-right: 6px;
    border-radius: 50%;
    background: var(--ink3);
    vertical-align: 1px;
  }

  .state.st-on::before {
    background: var(--warn);
  }

  .name:focus-visible {
    outline: 2px solid var(--focus, var(--ink2));
    outline-offset: 2px;
  }

  .state,
  .pre {
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .line .btn {
    margin-left: auto;
  }

  .btn {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    min-height: 30px;
    font: inherit;
    font-size: var(--fs-12);
    border: 1px solid var(--line2);
    background: none;
    color: var(--ink);
    border-radius: 6px;
    padding: 0 12px;
    cursor: pointer;
  }

  .sw {
    position: relative;
    width: 22px;
    height: 12px;
    border-radius: 999px;
    background: var(--s3);
  }

  .sw span {
    position: absolute;
    top: 1px;
    left: 1px;
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: var(--ink3);
  }

  @media (prefers-reduced-motion: reduce) {
    .chev {
      transition: none;
    }
  }

  .btn[aria-disabled='true'] {
    color: var(--ink3);
    cursor: not-allowed;
  }

  .btn.brake {
    border-color: var(--warn);
  }

  .warn {
    color: var(--warn);
  }

  .why,
  .dim {
    margin: var(--sp-4, 4px) 0 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .arm {
    display: grid;
    gap: var(--sp-8);
    max-width: 520px;
    padding-top: var(--sp-8);
  }

  .reason {
    display: grid;
    gap: 2px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .reason em {
    font-style: normal;
    color: var(--warn);
  }

  .reason textarea {
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink);
    background: var(--bg);
    border: 1px solid var(--line2);
    border-radius: 4px;
    padding: 4px 6px;
  }

  .pres {
    list-style: none;
    margin: var(--sp-8) 0 0;
    padding: 0;
    display: grid;
    gap: 2px;
    font-size: var(--fs-12);
  }

  .pres li {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-8);
  }

  .pres .mark {
    min-width: 5.5em;
    color: var(--ink3);
  }

  .pres .blocked .mark {
    color: var(--warn);
    font-weight: 600;
  }

  .facts {
    display: grid;
    margin: var(--sp-8) 0 0;
    max-width: 560px;
    font-size: var(--fs-12);
  }

  .facts div {
    display: grid;
    grid-template-columns: 7em minmax(0, 1fr);
    gap: var(--sp-8);
    padding: 2px 0;
  }

  .facts dt {
    color: var(--ink3);
  }

  .facts dd {
    margin: 0;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .items {
    list-style: none;
    margin: var(--sp-8) 0 0;
    padding: 0;
    display: grid;
    gap: 2px;
    max-width: 640px;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .items li {
    overflow-wrap: anywhere;
  }

  .mono {
    font-family: var(--f-mono);
  }
</style>
