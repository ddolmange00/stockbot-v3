<script lang="ts">
  /**
   * P-11 명령 확인 모달(plan/UI.md §6 · §22) — 가운데 2단.
   * 1단: 무엇을 · 대상 id · 사유(필수) · 현재 revision(연 순간 서버 값 — 이 값이 명령의 expected_revision).
   * 2단: 영향 요약(사전 COMMAND_EFFECT + 서버 주의 문장) + 밀어서 확인 컨트롤 하나. 보낸 뒤 손잡이는 서버 영수증 phase 만 따른다.
   * 결과 = 컨트롤 안(체크·거부) + 아래 영수증(명령 id · 상태 · 사유 원문 · revision). 영수증은 P-10 기록에도 남는다.
   * 허용 여부는 서버 값(`allowed`)만 본다 — 여기서 판정하지 않는다.
   */
  import { commandDesk } from '../../data/commands.svelte';
  import {
    fetchReceipt,
    newCommandId,
    postCommand,
    scopeOf,
    type CommandError,
    type CommandKind,
    type Receipt,
    type ScopeKey,
  } from '../../data/commands';
  import { COMMAND_EFFECT, say } from '../../glossary';
  import CommandReceipt from '../CommandReceipt.svelte';
  import Modal from '../Modal.svelte';
  import { overlays, type OverlayEntry } from '../overlay.svelte';
  import type { ServerPhase } from '../slide';
  import SlideConfirm from '../SlideConfirm.svelte';

  let { entry, kind, scope }: { entry: OverlayEntry; kind: CommandKind; scope: ScopeKey } = $props();

  const POLL_MS = 250;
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
  let server = $state<ServerPhase | null>(null);
  let receipt = $state.raw<Receipt | null>(null);
  let refused = $state.raw<CommandError | null>(null);
  let fired = $state(false);
  let polling: ReturnType<typeof setTimeout> | null = null;

  const token = $derived(live?.csrf_token ?? null);
  const allowed = $derived(liveRow?.allowed === true && token !== null && opened.target !== null && opened.revision !== null);
  const why = $derived(
    liveRow && !liveRow.allowed
      ? `${say('commandBlock', liveRow.block, '보낼 수 없음')} — ${liveRow.blank_reason ?? '사유 미제공'}`
      : commandDesk.state.kind === 'off'
        ? commandDesk.state.reason
        : live && !live.configured
          ? (live.blank_reason ?? '운영 명령 통로 미설정')
          : opened.revision === null
            ? (liveScope?.revision_blank_reason ?? '현재 revision 을 모름 — 보내지 않음')
            : null,
  );
  const reasonOk = $derived(reason.trim().length > 0 && reason.trim().length <= reasonMax);

  $effect(() => commandDesk.demand(`p11-${entry.id}`));
  $effect(() => () => {
    if (polling) clearTimeout(polling);
  });

  function follow(next: Receipt): void {
    receipt = next;
    server = next.phase;
    commandDesk.record(next);
    if (next.settled) {
      void commandDesk.refresh();
      return;
    }
    polling = setTimeout(async () => {
      const got = await fetchReceipt(next.command_id);
      if (got.ok) follow(got.value.data);
      else {
        // 영수증을 못 받았다고 명령이 없던 일이 되지 않는다 — 서버 상태를 모름으로 두고 멈춘다.
        refused = got.error;
      }
    }, POLL_MS);
  }

  async function fire(): Promise<void> {
    if (fired || !token || !opened.target || opened.revision === null) return;
    fired = true;
    const got = await postCommand(token, {
      command_id: commandId,
      kind,
      target: opened.target,
      expected_revision: opened.revision,
      reason: reason.trim(),
    });
    if (got.ok) follow(got.value.data);
    else {
      refused = got.error;
      server = 'FAILED';
    }
  }
</script>

<Modal {entry} title={`운영 명령 — ${say('humanCommand', kind)}`}>
  {#snippet subtitle()}
    P-11 · {SCOPE_WORD[scope]} · {step === 1 ? '1단 무엇을·왜' : '2단 영향 확인·보내기'}
  {/snippet}

  {#if step === 1}
    <dl class="kv">
      <div><dt>무엇을</dt><dd><strong>{say('humanCommand', kind)}</strong><span class="effect">{COMMAND_EFFECT[kind] ?? ''}</span></dd></div>
      <div><dt>대상</dt><dd>{#if opened.target}<span class="mono">{opened.target.kind}:{opened.target.id}</span> · {SCOPE_WORD[scope]}{:else}대상 없음{/if}</dd></div>
      <div>
        <dt>현재 revision</dt>
        <dd>
          <span class="mono">{opened.revision ?? '—'}</span>
          {#if liveScope && liveScope.revision !== opened.revision}<span class="warn"> · 연 뒤 바뀜: 지금 {liveScope.revision ?? '—'} (보호 명령은 통과하고 원장에 기록)</span>{/if}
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
      <p class="dim">사유 — {reason.trim()}</p>
    </section>
    <SlideConfirm label={say('humanCommand', kind)} enabled={allowed || fired} {server} onfire={() => void fire()} />
    {#if !fired && why}<p class="why">{why}</p>{/if}
    {#if refused}
      <p class="why">보내지 않음·확인 실패 — <span class="mono">{refused.code}</span> {refused.message}{refused.status === 0 ? '' : ` (HTTP ${refused.status})`}</p>
    {/if}
    {#if receipt}<CommandReceipt {receipt} />{/if}
  {/if}

  {#snippet footer()}
    <div class="actions">
      {#if step === 1}
        <button type="button" class="btn" onclick={() => overlays.close(entry.id)}>취소</button>
        <button type="button" class="btn primary" aria-disabled={!reasonOk || !allowed} onclick={() => { if (reasonOk && allowed) step = 2; }}>다음 — 영향 확인</button>
      {:else}
        <button type="button" class="btn" aria-disabled={fired} onclick={() => { if (!fired) step = 1; }}>뒤로</button>
        <button type="button" class="btn" onclick={() => overlays.close(entry.id)}>{fired ? '닫기' : '취소'}</button>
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
    padding: 9px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  dt {
    color: var(--ink3);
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
    color: var(--warn);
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
    color: var(--warn);
    font-size: var(--fs-13);
  }

  .dim {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .why {
    margin-top: 10px;
    font-size: var(--fs-13);
    color: var(--warn);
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
    background: var(--accent-soft);
  }

  .btn[aria-disabled='true'] {
    color: var(--ink3);
    cursor: not-allowed;
  }
</style>
