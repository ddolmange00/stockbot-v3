<script lang="ts">
  /**
   * P-12 조치 요청(TERDIEN 시안 OvRequest · plan/UI.md §5.6 "행 → P-12 조치 요청 모달") — 시스템 › 요청·알림의 요청 한 줄을 연다.
   * 값 = `ui.safety.v1 owner_requests.items[]`(id · 제목 · 급함 · 시작 시각) 그대로. 시안의 사유·방법·근거·대상·요청자와
   * [처리]·[반려]·[요청 보내기]는 서버 계약이 없어 그리지 않고 계약 공백으로 등록한다(요청 원장 쓰기 계약 없음 — 지어내지 않음).
   *
   * 셸의 오버레이 관리자(overlay.svelte.ts · OverlayHost — 셸 트랙 소유)에 'request' 종류가 아직 없어 네이티브 `<dialog>` 모달로 연다:
   * 위층(top layer) · 뒤 inert · Esc · 포커스 복귀를 브라우저가 맡는다. 꼴·모션은 셸 Modal 과 같은 토큰(720px · 12px 올라오며 .98→1 · 240ms).
   * 페이지 위에서만 열리므로 모달 위 모달이 생기지 않는다.
   */
  import type { OwnerRequestItem } from '../../data/contracts';
  import { ago, kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Term from '../../widgets/Term.svelte';

  let { item, open = $bindable(false), blankReason = null }: { item: OwnerRequestItem | null; open?: boolean; blankReason?: string | null } = $props();

  let dlg: HTMLDialogElement | undefined = $state();
  let returnTo: HTMLElement | null = null;

  $effect(() => {
    if (!dlg) return;
    if (open && !dlg.open) {
      returnTo = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      dlg.showModal();
    } else if (!open && dlg.open) {
      dlg.close();
    }
  });

  function onclose() {
    open = false;
    const el = returnTo;
    returnTo = null;
    if (el?.isConnected) requestAnimationFrame(() => el.focus({ preventScroll: true }));
  }

  /** 뒤(backdrop)를 누르면 닫는다 — 대화상자 바깥 좌표의 누름만. */
  function onpointerdown(e: PointerEvent) {
    if (!dlg || e.target !== dlg) return;
    const r = dlg.getBoundingClientRect();
    if (e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom) open = false;
  }
</script>

<dialog bind:this={dlg} class="rq" aria-labelledby="rq-title" {onclose} {onpointerdown}>
  {#if item}
    {#if open}
      <ContractGap field="P-12 조치 요청 › 사유 · 방법 · 근거 · 대상 · 요청자" reason="ui.safety.v1 owner_requests.items = id · title · severity · since 만" />
      <ContractGap field="P-12 조치 요청 › 처리 · 반려 · 요청 만들기" reason="요청 원장 쓰기(처리·반려·새 요청) 계약 없음" />
    {/if}
    <header class="hd">
      <h2 id="rq-title">{item.title ?? '제목 없음'}</h2>
      <span class="m mu id">{item.id ?? 'id 없음'}</span>
      <button type="button" class="x" aria-label="닫기 (Esc)" onclick={() => (open = false)}>
        <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" /></svg>
      </button>
    </header>
    <dl class="bd">
      <dt>급함</dt>
      <dd><Term domain="severity" code={item.severity} empty="값 없음" /></dd>
      <dt>시작</dt>
      <dd class="m">{#if item.since}{kstStamp(item.since, now.minute)} · {ago(item.since, now.minute)}{:else}시각 값 없음{/if}</dd>
      <dt>원천</dt>
      <dd class="mu">조치 요청 원장 · ui.safety.v1</dd>
      {#if blankReason}
        <dt>원장</dt>
        <dd class="mu">{blankReason}</dd>
      {/if}
    </dl>
    <footer class="ft">
      <button type="button" class="btn" onclick={() => (open = false)}>닫기</button>
    </footer>
  {/if}
</dialog>

<style>
  .rq {
    width: min(720px, calc(100vw - 32px));
    max-height: min(84vh, calc(100dvh - 96px));
    margin: max(48px, 8vh) auto auto;
    padding: 0;
    border: 1px solid var(--line2);
    border-radius: var(--r-overlay, 12px);
    background: var(--s1);
    color: var(--ink);
    box-shadow: var(--shadow-overlay);
    font-size: 13px;
  }
  .rq[open] {
    animation: rq-in var(--dur-modal, 240ms) var(--ease, cubic-bezier(0.22, 1, 0.36, 1));
  }
  .rq::backdrop {
    background: var(--scrim, rgb(0 0 0 / 0.32));
    backdrop-filter: blur(6px);
    animation: rq-fade var(--dur-modal, 240ms) var(--ease, ease);
  }
  @keyframes rq-in {
    from {
      opacity: 0;
      transform: translateY(12px) scale(0.98);
    }
  }
  @keyframes rq-fade {
    from {
      opacity: 0;
    }
  }
  .hd {
    display: flex;
    align-items: baseline;
    gap: 10px;
    padding: 16px 16px 12px;
    border-bottom: 1px solid var(--line);
  }
  h2 {
    margin: 0;
    flex: 0 1 auto;
    font-size: 18px;
    font-weight: 600;
    line-height: 1.35;
  }
  .id {
    font-size: 12px;
  }
  .x {
    margin-left: auto;
    align-self: flex-start;
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
    border: 0;
    border-radius: var(--r-chip, 4px);
    background: none;
    color: var(--ink2);
    cursor: pointer;
    transition: background var(--dur-hover, 120ms) var(--ease, ease);
  }
  .x:hover {
    background: var(--s2);
    color: var(--ink);
  }
  .bd {
    display: grid;
    grid-template-columns: 64px 1fr;
    gap: 8px 16px;
    margin: 0;
    padding: 14px 16px;
  }
  dt {
    color: var(--ink3);
  }
  dd {
    margin: 0;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .m {
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
  }
  .mu {
    color: var(--ink3);
  }
  .ft {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    padding: 12px 16px;
    border-top: 1px solid var(--line);
  }
  .btn {
    height: 30px;
    padding: 0 12px;
    border: 1px solid var(--line2);
    border-radius: 6px;
    background: none;
    color: var(--ink);
    font: inherit;
    cursor: pointer;
  }
  .btn:hover {
    background: var(--s2);
  }
  .rq button:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }
  @media (max-width: 760px) {
    .rq {
      width: 100vw;
      max-width: 100vw;
      height: 100dvh;
      max-height: 100dvh;
      margin: 0;
      border-radius: 0;
      border: 0;
    }
    .rq[open] {
      animation-name: rq-up;
    }
    @keyframes rq-up {
      from {
        opacity: 0;
        transform: translateY(32px);
      }
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .rq[open] {
      animation: rq-fade 150ms linear;
    }
    .rq::backdrop {
      animation: rq-fade 150ms linear;
    }
  }
</style>
