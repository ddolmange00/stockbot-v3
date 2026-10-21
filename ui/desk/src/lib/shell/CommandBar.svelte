<script lang="ts">
  /**
   * §22 운영 명령 단추 줄 — 플랫폼(종료 절차 · 정지): P-10 · 시스템. 단추마다 이름(사전) + 아래 한 줄 영향(COMMAND_EFFECT).
   * 계좌 명령은 계좌마다 자동매매 스위치(AutoSwitch — 정민님 2026-10-21)가 보낸다.
   * 켜짐·꺼짐과 꺼진 사유·주의 문장은 서버 `ui.human_command.v1` 값 그대로(러너 자신의 상태로 서버가 정한다).
   * 누르면 P-11 확인 모달이 열린다 — 이 줄 자체는 아무것도 보내지 않는다.
   * `compact` = 한 줄 단추만(자동매매 Z1 운용 띠, TERDIEN 시안) — 영향·꺼진 사유·주의 문장은 단추 툴팁으로(같은 서버 값, 줄만 접음).
   */
  import { commandDesk } from '../data/commands.svelte';
  import { scopeOf, type CommandKind, type ScopeKey } from '../data/commands';
  import { reasonText } from '../blank';
  import { COMMAND_EFFECT, say } from '../glossary';
  import LoadingNote from '../widgets/state/LoadingNote.svelte';
  import Mark from '../widgets/state/Mark.svelte';
  import Skeleton from '../widgets/state/Skeleton.svelte';
  import { overlays } from './overlay.svelte';
  import { tip } from './tooltip.svelte';

  let { scope, owner, compact = false }: { scope: ScopeKey; owner: string; compact?: boolean } = $props();

  /** 압축 줄의 단추 툴팁 — 영향 한 줄 · 꺼진 사유 또는 서버 주의 문장(전문). */
  function tipOf(item: Item): string {
    return [COMMAND_EFFECT[item.kind] ?? null, item.why ?? (item.allowed ? item.notice : null)].filter((x): x is string => !!x).join(' · ');
  }

  $effect(() => commandDesk.demand(`bar-${owner}`));

  type Item = { key: string; kind: string; allowed: boolean; why: string | null; notice: string | null };

  const cs = $derived(commandDesk.state);
  const data = $derived(cs.kind === 'ready' ? cs.env.data : cs.kind === 'error' ? (cs.env?.data ?? null) : null);
  const s = $derived(data ? scopeOf(data, scope) : null);

  const items = $derived.by((): Item[] => {
    if (!s) return [];
    const out: Item[] = [];
    for (const c of s.commands) {
      const why = c.allowed ? null : `${say('commandBlock', c.block, '보낼 수 없음')} — ${reasonText(c.blank_reason)}`;
      // 순서는 서버 순서.
      out.push({ key: c.kind, kind: c.kind, allowed: c.allowed && cs.kind === 'ready', why, notice: c.notice });
    }
    return out;
  });

  const offReason = $derived(
    cs.kind === 'off'
      ? cs.reason
      : cs.kind === 'error'
        ? `운영 명령 상태를 받지 못함 — ${cs.error.code} ${cs.error.message}`
        : data && !data.configured
          ? (data.blank_reason ?? '운영 명령 통로 미설정')
          : (data?.blank_reason ?? null),
  );

  // 브레이크가 모두 같은 사유로 꺼져 있으면(예: 계좌를 모름) 사유는 한 번만 — 단추 밑에 되풀이하지 않는다.
  // 킬 해제·재개는 그 자체의 사유(킬·일시정지 상태 · 가동 확인)라 따로 둔다.
  const shared = $derived.by((): string | null => {
    const whys = items.filter((i) => i.kind !== 'KILL_RELEASE' && i.kind !== 'RESUME_NEW_RISK').map((i) => i.why);
    return whys.length > 1 && whys[0] !== null && whys.every((w) => w === whys[0]) ? whys[0] : null;
  });

  // 서버 주의 문장(notice)이 단추마다 같으면 한 번만(2026-10-11 D1 — 단추 밑 5줄 반복 제거).
  const sharedNotice = $derived.by((): string | null => {
    const ns = items.filter((i) => i.allowed).map((i) => i.notice);
    return ns.length > 1 && ns[0] !== null && ns.every((n) => n === ns[0]) ? ns[0] : null;
  });

  /** 서버 문장의 첫 마디(" — " 앞) — 단추 밑에는 이것만, 전문은 빈 원을 올리면(Mark). 글을 새로 짓지 않는다. */
  function head(text: string): string {
    const i = text.indexOf(' — ');
    return i > 0 ? text.slice(0, i) : text;
  }

  function open(item: Item, event: MouseEvent): void {
    if (!item.allowed) return;
    overlays.open('modal', { type: 'command', kind: item.kind as CommandKind, scope }, { returnFocus: event.currentTarget as HTMLElement });
  }
</script>

<div class="bar" class:compact data-scope={scope}>
  {#if cs.kind === 'idle'}
    <!-- 단추 자리를 먼저 잡는다(명령 상태가 도착해도 아래 구획이 밀리지 않게 — §11 레이아웃 이동 0). -->
    <div class="sk-wrap">
      <LoadingNote label="운영 명령" overlay />
      <ul class="cmds" aria-hidden="true">
        {#each [0, 1, 2, 3, 4] as i (i)}
          <li><Skeleton width="100%" height="32px" /><Skeleton width="70%" height="12px" /></li>
        {/each}
      </ul>
    </div>
  {/if}
  {#if offReason && (!compact || !items.length)}<p class="note">{offReason}</p>{/if}
  {#if compact}
    {#if items.length}
      <ul class="cmds row" aria-label="운영 명령">
        {#each items as item (item.key)}
          <li>
            <button type="button" class="cmd" aria-disabled={!item.allowed} onclick={(e) => open(item, e)} use:tip={tipOf(item) || null} aria-label={tipOf(item) ? `${say('humanCommand', item.kind)} — ${tipOf(item)}` : undefined}>
              {say('humanCommand', item.kind)}
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  {:else}
  {#if shared && shared !== offReason}<p class="note"><Mark tone="muted" reason={shared} text={head(shared)} /></p>{/if}
  {#if sharedNotice}<p class="note"><Mark tone="warn" reason={sharedNotice} text={head(sharedNotice)} /></p>{/if}
  {#if items.length}
    <ul class="cmds">
      {#each items as item (item.key)}
        <li>
          <button type="button" class="cmd" aria-disabled={!item.allowed} onclick={(e) => open(item, e)}>
            {say('humanCommand', item.kind)}
          </button>
          <span class="effect">{COMMAND_EFFECT[item.kind] ?? ''}</span>
          {#if item.why && item.why !== shared}<span class="why"><Mark tone="muted" label={say('humanCommand', item.kind)} reason={item.why} text={head(item.why)} /></span>{:else if item.allowed && item.notice && item.notice !== sharedNotice}<span class="notice"><Mark tone="warn" label={say('humanCommand', item.kind)} reason={item.notice} text={head(item.notice)} /></span>{/if}
        </li>
      {/each}
    </ul>
  {/if}
  {/if}
</div>

<style>
  .bar {
    display: grid;
    gap: 8px;
  }

  /* 압축 — 한 줄 단추(높이 26 · 12.5px), 넘치면 다음 줄로. */
  .cmds.row {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .compact .cmd {
    min-height: 26px;
    padding: 0 10px;
    border-radius: var(--r-ctl);
    font-size: 12.5px;
  }

  .sk-wrap {
    position: relative;
  }

  .note {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .cmds {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
    gap: 10px 16px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .cmds li {
    display: grid;
    align-content: start;
    gap: 3px;
    min-width: 0;
  }

  .cmd {
    justify-self: start;
    min-height: 32px;
    padding: 4px 12px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    color: var(--ink);
    font-size: var(--fs-14);
    text-align: left;
  }

  .cmd:hover:not([aria-disabled='true']) {
    background: var(--s2);
  }

  .cmd[aria-disabled='true'] {
    color: var(--ink3);
    border-style: dashed;
    cursor: not-allowed;
  }

  .effect {
    font-size: var(--fs-12);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .why {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .notice {
    font-size: var(--fs-12);
    color: var(--ink);
    overflow-wrap: anywhere;
  }
</style>
