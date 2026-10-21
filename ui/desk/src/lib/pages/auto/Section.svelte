<script lang="ts">
  /**
   * 구획 — 머리(이름 · 상태 한 줄 · 이동 링크) + 몸통. 영문 대문자 칸 표지는 두지 않는다(2026-10-07 대표님 "없애 규정대로").
   * 브리핑 보드와 같은 결: 박스 없이 위 가는 선 · 여백 · 글자 위계.
   * 상태 줄은 말줄임 없이 접힌다.
   * `observe` = 서버가 이 구획 값에 실어 보낸 권한 코드 — 판단 권한 0 이면 제목 옆에 관측 표지 하나(러너가 읽지 않는 연구·관측 구획,
   * desk ↔ runner parity 2). 모르는 코드·없는 코드면 표지 없음.
   * 제목 단계는 감싼 구획에서 이어받는다(문맥 `section-level`, 기본 2 — 2026-10-14 종목분석 한 문서: 절 안에 든 구획은 h3 · 작은 머리).
   * `dense` = TERDIEN 시안(10-19 확정)의 촘촘한 구획 — 13px 제목 · 같은 줄 상태 · 위 선 뒤 10px. 다른 페이지는 기본 그대로.
   */
  import { getContext, setContext, type Snippet } from 'svelte';
  import { router } from '../../router.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import ObserveMark from '../../widgets/state/ObserveMark.svelte';
  import type { Tone } from './view';

  let {
    id,
    title,
    meta = null,
    action,
    observe = null,
    dense = false,
    tools,
    children,
  }: {
    id: string;
    title: string;
    meta?: { tone: Tone; text: string; tip?: string | null } | null;
    action?: { href: string; label: string };
    observe?: string | null;
    dense?: boolean;
    /** 머리 줄 오른쪽 끝 도구(보기 전환 등) — 있으면. */
    tools?: Snippet;
    children: Snippet;
  } = $props();

  const level: number = getContext<number | undefined>('section-level') ?? 2;
  setContext('section-level', level + 1);
  const tag = `h${Math.min(level, 6)}`;
</script>

<section class="zone" class:dense aria-labelledby="zone-{id}-t" data-zone={id}>
  <header class="zh">
    <div class="ttl">
      <svelte:element this={tag} id="zone-{id}-t" class="zt" class:sub={level > 2}>{title}</svelte:element>
      <ObserveMark code={observe} label={title} />
    </div>
    {#if meta}
      <span class="meta tone-{meta.tone}" use:tip={meta.tip ?? null}><span class="dot" aria-hidden="true"></span>{meta.text}</span>
    {/if}
    {#if action}<a class="act" href={router.href(action.href)}>{action.label}</a>{/if}
    {#if tools}<div class="tools">{@render tools()}</div>{/if}
  </header>
  <div class="zb">{@render children()}</div>
</section>

<style>
  .zone {
    container-type: inline-size;
    display: grid;
    align-content: start;
    min-width: 0;
    border-top: 1px solid var(--line);
    padding-top: 14px;
  }

  .zh {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    column-gap: 16px;
    row-gap: 4px;
    min-width: 0;
    margin-bottom: 14px;
  }

  /* 제목은 줄어들 수 있다 — 긴 제목이 폰 화면 밖으로 밀려 나가지 않고 줄을 바꾼다(2026-09-28 폰 점검). */
  .ttl {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    column-gap: 8px;
    row-gap: 4px;
    flex: 0 1 auto;
    min-width: 0;
  }

  .zt {
    min-width: 0;
    font-size: var(--fs-18);
    font-weight: 600;
    line-height: 1.25;
    letter-spacing: -0.01em;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  /* 절 안에 든 구획(h3) — 절 머리보다 한 단 작게. */
  .zt.sub {
    font-size: var(--fs-15);
  }

  .meta {
    flex: 1 1 220px;
    min-width: 0;
    padding-bottom: 2px;
    font-size: var(--fs-12);
    line-height: 18px;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .dot {
    display: inline-block;
    width: 6px;
    height: 6px;
    margin-right: 6px;
    border-radius: 50%;
    vertical-align: 1px;
    background: currentColor;
  }

  .tone-ok .dot {
    color: var(--ok);
  }

  .tone-warn {
    color: var(--ink);
  }

  .tone-crit {
    color: var(--ink);
  }

  .act {
    flex: none;
    padding-bottom: 2px;
    font-size: var(--fs-13);
    color: var(--ink2);
    white-space: nowrap;
    border-bottom: 1px solid transparent;
  }

  .act:hover {
    color: var(--ink);
    border-bottom-color: var(--line2);
  }

  .zb {
    min-width: 0;
  }

  .tools {
    flex: none;
    margin-left: auto;
    align-self: center;
  }

  /* 시안 밀도 — 제목 13px · 상태는 제목 줄 기준선에 붙고 · 이동 링크는 오른쪽 끝. */
  .zone.dense {
    padding-top: 10px;
  }

  .dense .zh {
    align-items: baseline;
    column-gap: 12px;
    margin-bottom: 6px;
  }

  .dense .zt,
  .dense .zt.sub {
    font-size: var(--fs-13);
    font-weight: 600;
    letter-spacing: 0;
  }

  .dense .meta {
    flex: 0 1 auto;
    padding-bottom: 0;
  }

  /* 뜻 없는(muted) 상태엔 점을 두지 않는다 — 점은 정상·주의 같은 의미가 있을 때만. */
  .dense .meta.tone-muted .dot {
    display: none;
  }

  .dense .meta.tone-warn .dot {
    color: var(--warn);
  }

  .dense .act {
    margin-left: auto;
    padding-bottom: 0;
    font-size: var(--fs-12);
  }

  /* 폰 밀도(mobile.css 와 같은 경계) — 위 선 뒤 10px · 머리 아래 8px. */
  @media (max-width: 760px) {
    .zone {
      padding-top: 10px;
    }

    .zh {
      column-gap: 10px;
      margin-bottom: 8px;
    }

    .meta {
      flex-basis: 160px;
      line-height: 16px;
    }

    .act {
      font-size: var(--fs-12);
    }
  }
</style>
