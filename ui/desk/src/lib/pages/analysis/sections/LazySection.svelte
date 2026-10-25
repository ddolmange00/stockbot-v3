<script lang="ts">
  /**
   * 절 하나 — 머리(이름 · 관측 표지)와 몸통을 늘 그리고(레이아웃 이동 0: 몸통은 받기 전 골격), 화면 가까이 오면 한 번 그 절이 읽는
   * 본문을 요청한다(`onneed`). 주소의 절로 바로 내려온 경우도 같은 길(관측자가 곧바로 보인다고 알린다).
   * 스크롤 목표는 이 요소(`sec-<id>`) — 머리(상단 바·주의 띠)와 절 목차 높이만큼 위를 비운다.
   */
  import type { Snippet } from 'svelte';
  import { sectionDef, sectionDomId, type SectionId } from './sections';
  import { tip } from '../../../shell/tooltip.svelte';

  let {
    id,
    observe = null,
    meta = null,
    folded = null,
    onneed,
    children,
  }: {
    id: SectionId;
    /** 서버 권한 코드 — 판단 권한 0 이면 제목 옆 관측 표지(`Section` 과 같음). */
    observe?: string | null;
    meta?: { tone: 'ok' | 'warn' | 'crit' | 'muted'; text: string; tip?: string | null } | null;
    /** 접힌 절의 한 줄(펀드의 회사 전용 절, plan/UI.md §26.3) — 있으면 몸통 대신 이 줄만 그리고 본문을 요청하지 않는다. */
    folded?: string | null;
    /** 처음 화면 가까이 왔을 때 한 번 — 페이지가 이 절의 본문을 요청한다. */
    onneed: (id: SectionId) => void;
    children: Snippet;
  } = $props();

  const def = $derived(sectionDef(id));
  let el = $state<HTMLElement | null>(null);
  let asked = false;

  $effect(() => {
    const node = el;
    if (!node || asked || folded) return;
    // 한 화면 아래까지 미리(내려 읽는 속도보다 응답이 먼저 오게). 관측자가 없는 환경(시험)은 바로 요청.
    if (typeof IntersectionObserver === 'undefined') {
      asked = true;
      onneed(id);
      return;
    }
    const io = new IntersectionObserver(
      (entries) => {
        if (asked || !entries.some((e) => e.isIntersecting)) return;
        asked = true;
        io.disconnect();
        onneed(id);
      },
      { rootMargin: '100% 0px 100% 0px' },
    );
    io.observe(node);
    return () => io.disconnect();
  });
</script>

<!-- 탭 이름이 이 절의 이름이다(정민님 10-19 시안 — 탭 바로 아래 내용, 제목 줄을 다시 두지 않는다). -->
<section class="sec" id={sectionDomId(id)} data-section={id} aria-label={def.label} bind:this={el}>
  {#if observe || (meta && meta.tone !== 'muted')}
    <p class="meta">
      {#if observe}<span>관측 · {observe}</span>{/if}
      {#if meta && meta.tone !== 'muted'}<span class={meta.tone} use:tip={meta.tip ?? null}>{meta.text}</span>{/if}
    </p>
  {/if}
  {#if folded}<p class="fold">{folded}</p>{:else}{@render children()}{/if}
</section>

<style>
  .sec {
    min-width: 0;
    /* 절로 스크롤하면 머리(상단 바 · 주의 띠)와 고정 목차 아래에 제목이 온다. */
    scroll-margin-top: calc(var(--masthead-h) + var(--analysis-tabs-h, 0px) + 52px);
  }

  .sec {
    display: grid;
    /* 열 = 화면 폭까지만(암묵 auto 열은 안쪽 최소 폭 — 호가 열지도 · 차트 — 만큼 넓어져 폰에서 오른쪽이 잘렸다, 10-25 390 실측 603px). */
    grid-template-columns: minmax(0, 1fr);
    align-content: start;
    gap: 8px;
    padding-top: 12px;
  }

  .meta {
    display: flex;
    gap: 12px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .warn {
    color: var(--warn);
  }

  .crit {
    color: var(--crit);
  }

  .ok {
    color: var(--ink2);
  }

  .fold {
    font-size: var(--fs-13);
    color: var(--ink3);
  }
</style>
