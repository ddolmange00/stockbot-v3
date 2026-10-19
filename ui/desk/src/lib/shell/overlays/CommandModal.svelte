<script lang="ts">
  /**
   * P-11 명령 확인 모달(plan/UI.md §6 · §22) — 가운데 2단.
   * 1단: 무엇을 · 대상 id · 사유(필수) · 현재 revision(연 순간 서버 값 — 이 값이 명령의 expected_revision).
   * 2단: 영향 요약(사전 COMMAND_EFFECT + 서버 주의 문장) + 밀어서 확인 컨트롤 하나. 보낸 뒤 손잡이는 서버 영수증 phase 만 따른다.
   * 결과 = 컨트롤 안(체크·거부) + 아래 영수증(명령 id · 상태 · 사유 원문 · revision). 영수증은 P-10 기록에도 남는다.
   * 허용 여부는 서버 값(`allowed`)만 본다 — 여기서 판정하지 않는다.
   */
  import { commandDesk } from '../../data/commands.svelte';
  import { newCommandId, scopeOf, type CommandKind, type ScopeKey } from '../../data/commands';
  import { reasonText } from '../../blank';
  import { COMMAND_EFFECT, say } from '../../glossary';
  import CommandReceipt from '../CommandReceipt.svelte';
  import Modal from '../Modal.svelte';
  import { CommandSend } from '../commandSend.svelte';
  import { overlays, type OverlayEntry } from '../overlay.svelte';
  import SlideConfirm from '../SlideConfirm.svelte';

  let { entry, kind, scope }: { entry: OverlayEntry; kind: CommandKind; scope: ScopeKey } = $props();

  const SCOPE_WORD: Record<ScopeKey, string> = { KR: '국장', US: '미장', PLATFORM: '플랫폼(러너 스택 전체)' };

  const live = $derived(commandDesk.state.kind === 'ready' ? commandDesk.state.env.data : null);
  const liveScope = $derived(live ? scopeOf(live, scope) : null);
  const liveRow = $derived(liveScope?.commands.find((c) => c.kind === kind) ?? null);

  // 연 순간의 서버 값 — 1단에 보인 revision·대상이 명령에 실린다(열어 둔 사이 바뀌면 둘 다 보인다).
  const opened = (() => {
    const s = commandDesk.state.kind === 'ready' ? scopeOf(commandDesk.state.env.data, scope) : null;
    return { target: s?.target ?? null, revision: s?.revision ?? null };
  })();
  const prefix = commandDesk.state.kind === 'ready' ? commandDesk.state.env.data.limits.id_prefix : 'desk-';
  const reasonMax = commandDesk.state.kind === 'ready' ? commandDesk.state.env.data.limits.reason_max_chars : 500;
  const commandId = newCommandId(prefix, Date.now(), Math.random);

  let step = $state<1 | 2>(1);
  let reason = $state('');
  /** 보낸 뒤의 상태(서버 영수증 · 보내기 전 거절 · 결과 미확정) — 주문 창 · 실거래 켜기 패널과 같은 것. */
  const send = new CommandSend(commandId);

  const token = $derived(live?.csrf_token ?? null);
  // 보호 명령은 revision 이 바뀌어도(또는 모르더라도) 원장이 통과시키고 차이를 기록한다 — revision 을 모르면 0 을 싣고 그렇게 적는다.
  const protective = $derived(liveRow?.risk_class === 'RISK_REDUCING');
  const sendRevision = $derived(opened.revision ?? (protective ? 0 : null));
  const allowed = $derived(liveRow?.allowed === true && token !== null && opened.target !== null && sendRevision !== null);
  const why = $derived(
    liveRow && !liveRow.allowed
      ? `${say('commandBlock', liveRow.block, '보낼 수 없음')} — ${reasonText(liveRow.blank_reason)}`
      : commandDesk.state.kind === 'off'
        ? commandDesk.state.reason
        : live && !live.configured
          ? (live.blank_reason ?? '운영 명령 통로 미설정')
          : sendRevision === null
            ? `현재 revision 값 없음 — ${reasonText(liveScope?.revision_blank_reason)} — 보내지 않음`
            : null,
  );
  const reasonOk = $derived(reason.trim().length > 0 && reason.trim().length <= reasonMax);

  $effect(() => commandDesk.demand(`p11-${entry.id}`));
  $effect(() => () => send.dispose());

  function fire(): void {
    if (send.fired || !token || !opened.target || sendRevision === null) return;
    void send.send(token, {
      command_id: commandId,
      kind,
      target: opened.target,
      expected_revision: sendRevision,
      reason: reason.trim(),
    });
  }
</script>

<Modal {entry} title={`${say('humanCommand', kind)} · ${SCOPE_WORD[scope]}`}>
  {#snippet subtitle()}
    {@const at = send.receipt ? 3 : step}
    <ol class="steps" aria-label="단계">
      {#each ['내용', '효과 · 확인', '영수증'] as label, i (label)}
        <li class:on={at === i + 1} class:done={at > i + 1} aria-current={at === i + 1 ? 'step' : undefined}><span class="n">{i + 1}</span>{label}</li>
      {/each}
    </ol>
  {/snippet}

  {#if step === 1}
    <dl class="kv">
      <div><dt>무엇을</dt><dd><strong>{say('humanCommand', kind)}</strong><span class="effect">{COMMAND_EFFECT[kind] ?? ''}</span></dd></div>
      <div><dt>대상</dt><dd>{#if opened.target}<span class="mono">{opened.target.kind}:{opened.target.id}</span> · {SCOPE_WORD[scope]}{:else}대상 없음{/if}</dd></div>
      <div>
        <dt>현재 revision</dt>
        <dd>
          <span class="mono">{opened.revision ?? '—'}</span>
          {#if opened.revision === null && protective}<span class="warn"> · 값 없음({reasonText(liveScope?.revision_blank_reason)}) — 보호 명령이라 0 을 싣고 보낸다: 원장이 실제 revision 과의 차이를 기록</span>{/if}
          {#if liveScope && liveScope.revision !== opened.revision}<span class="warn"> · 연 뒤 바뀜: 지금 {liveScope.revision ?? '—'} {protective ? '(보호 명령은 통과하고 원장에 기록)' : '(위험을 늘리는 명령은 거부됨 — 닫고 다시 열기)'}</span>{/if}
        </dd>
      </div>
      <div><dt>명령 id</dt><dd class="mono">{commandId}</dd></div>
    </dl>
    <label class="reason">
      <span>사유 <em>(필수)</em></span>
      <textarea bind:value={reason} rows="3" maxlength={reasonMax} placeholder="왜 이 명령을 내리는가 — 원장 옆 사유 기록에 남는다"></textarea>
    </label>
    {#if why}<p class="why">{why}</p>{/if}
  {:else}
    <section class="impact" aria-label="영향 요약">
      <p class="effect-big">{COMMAND_EFFECT[kind] ?? ''}</p>
      {#if liveRow?.notice}<p class="warn">{liveRow.notice}</p>{/if}
      {#if liveRow?.risk_class === 'RISK_REDUCING'}<p class="dim">보호 명령 — 대상 revision 이 바뀌어도 통과하고 그 사실이 원장에 기록된다(IN-0037)</p>{/if}
      {#if liveRow?.risk_class === 'RISK_INCREASING'}<p class="warn">위험을 늘리는 수동 해제 — 1단의 revision({opened.revision ?? '—'})이 지금과 같아야 보낸다(바뀌면 서버·원장이 거부) · 최신 상태 확인 · revision · 이 확인 · 승인 · OS 인증 사용자 다섯 증거가 원장에 남는다</p>{/if}
      <p class="dim">사유 — {reason.trim()}</p>
    </section>
    <SlideConfirm label={say('humanCommand', kind)} enabled={allowed || send.fired} server={send.server} onfire={fire} />
    {#if !send.fired && why}<p class="why">{why}</p>{/if}
    {#if send.refused}
      <p class="why">보내지 않음(서버가 보내기 전에 거절) — <span class="mono">{send.refused.code}</span> {send.refused.message} (HTTP {send.refused.status})</p>
    {/if}
    {#if send.unknown === 'checking'}
      <p class="why">결과 미확정 — 영수증 확인 중(명령 id <span class="mono">{commandId}</span>){#if send.lastError} · 마지막 오류 <span class="mono">{send.lastError.code}</span> {send.lastError.message}{/if}</p>
    {:else if send.unknown === 'unavailable'}
      <p class="why">결과 미확정 — 영수증 확인 불가. 명령이 원장에 들어갔을 수 있다 · P-10 명령 기록에서 id <span class="mono">{commandId}</span> 로 확인{#if send.lastError} · 마지막 오류 <span class="mono">{send.lastError.code}</span> {send.lastError.message}{/if}</p>
    {:else if send.unknown === 'absent'}
      <p class="why">결과 미확정 — 기록 없음(표면 재기동 뒤일 수 있음): 서버의 사유 기록·원장 어디에도 id <span class="mono">{commandId}</span> 가 없다 · P-10 명령 기록에서 다시 확인</p>
    {/if}
    {#if send.receipt}<CommandReceipt receipt={send.receipt} />{/if}
  {/if}

  {#snippet footer()}
    <div class="actions">
      {#if step === 1}
        <button type="button" class="btn" onclick={() => overlays.close(entry.id)}>취소</button>
        <button type="button" class="btn primary" aria-disabled={!reasonOk || !allowed} onclick={() => { if (reasonOk && allowed) step = 2; }}>다음 — 영향 확인</button>
      {:else}
        <button type="button" class="btn" aria-disabled={send.fired} onclick={() => { if (!send.fired) step = 1; }}>뒤로</button>
        <button type="button" class="btn" onclick={() => overlays.close(entry.id)}>{send.fired ? '닫기' : '취소'}</button>
      {/if}
    </div>
  {/snippet}
</Modal>

<style>
  .kv {
    display: grid;
    margin: 0 0 12px;
    border-top: 1px solid var(--line);
  }

  .kv div {
    display: grid;
    grid-template-columns: 104px minmax(0, 1fr);
    gap: 12px;
    padding: 6px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
  }

  dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .steps {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 16px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .steps li {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .steps .n {
    display: inline-grid;
    place-items: center;
    width: 16px;
    height: 16px;
    border: 1px solid var(--line2);
    border-radius: 50%;
    font: 600 10px/1 var(--f-mono);
  }

  .steps li.on {
    color: var(--ink);
    font-weight: 600;
  }

  .steps li.on .n {
    border-color: var(--ink);
    background: var(--ink);
    color: var(--bg);
  }

  .steps li.done .n {
    border-color: var(--ink2);
    color: var(--ink2);
  }

  dd {
    margin: 0;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .effect {
    display: block;
    margin-top: 2px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .reason {
    display: grid;
    gap: 6px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .reason em {
    font-style: normal;
    color: var(--ink);
  }

  textarea {
    width: 100%;
    padding: 8px 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    background: var(--s2);
    color: var(--ink);
    font: inherit;
    font-size: var(--fs-14);
    resize: vertical;
  }

  .impact {
    display: grid;
    gap: 6px;
    margin-bottom: 14px;
  }

  .effect-big {
    font-size: var(--fs-16);
    color: var(--ink);
  }

  .warn {
    color: var(--ink);
    font-size: var(--fs-13);
  }

  .dim {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .why {
    margin-top: 10px;
    font-size: var(--fs-13);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-13);
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }

  .btn {
    height: 34px;
    padding: 0 14px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    color: var(--ink);
    font-size: var(--fs-14);
  }

  .btn.primary {
    background: var(--s3);
  }

  .btn[aria-disabled='true'] {
    color: var(--ink3);
    cursor: not-allowed;
  }
</style>
