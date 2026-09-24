<script lang="ts">
  import { say } from '../glossary';
  /**
   * 주의 띠 — plan/UI.md §4.3 (ML-076). 상단 바 바로 아래 레이아웃 안의 한 줄(패널을 덮지 않음).
   * 평상 = 정상 램프 + 스냅샷 as-of · 이상 = 호박 램프 + 원인 한 문장 + [확인] · 확인 뒤 = 고정 호박 · 해소 = 평상 복귀.
   * 여러 건이면 "외 N건" → 주의 목록 드로어. 항목은 caution.svelte.ts(ui.safety.v1 · ui.health.v1 · 스트림 · 조회 실패 관측)만.
   * 평상 문구의 조치 요청 수는 owner_requests.open 원문 — 모르면(null) "조치 요청 미상 — 사유".
   */
  import { retryTopic } from '../data/client.svelte';
  import { ago, kstStamp } from '../format';
  import { now } from '../now.svelte';
  import Skeleton from '../widgets/state/Skeleton.svelte';
  import { caution, type CautionItem } from './caution.svelte';
  import { overlays } from './overlay.svelte';

  const view = $derived(caution.view);
  const first = $derived<CautionItem | null>(caution.unacked[0] ?? view.items[0] ?? null);
  const more = $derived(Math.max(0, view.items.length - 1));
  const snap = $derived(view.env?.data.surface_snapshot ?? null);
  const requestsText = $derived.by(() => {
    const data = view.env?.data;
    if (!data) return null;
    const open = data.owner_requests?.open ?? null;
    if (open !== null) return `조치 요청 ${open}`;
    return `조치 요청 미상 — ${data.owner_requests?.blank_reason ?? data.blank_reason ?? '사유 미제공'}`;
  });

  // 해소된 항목의 확인 기록을 지워, 같은 항목이 다시 생기면 다시 점멸하게 한다.
  $effect(() => {
    caution.prune(view.items);
  });

  // 스크린리더에는 항목 집합이 바뀔 때만 알린다(매초 갱신을 읽지 않게).
  const signature = $derived(view.items.map((i) => i.key).join('|'));
  let announcement = $state('');
  $effect(() => {
    const sig = signature;
    if (view.status === 'unknown') return;
    announcement = sig ? `주의 ${view.items.length}건: ${view.items[0].title}` : '정상 — 경보 없음';
  });

  function openList() {
    overlays.open('drawer', { type: 'caution', focus: 'all' });
  }
</script>

<div class="annun" data-state={view.status === 'caution' ? caution.lamp : view.status} role="region" aria-label="주의 띠">
  <span class="lamp" aria-hidden="true"></span>

  {#if view.status === 'unknown'}
    <span class="label">확인 중</span>
    <span class="text"><Skeleton width="min(320px, 50vw)" height="14px" /></span>
  {:else if view.status === 'nominal'}
    <span class="label">정상</span>
    <span class="text">
      경보 0 · {requestsText}
      {#if snap?.as_of}
        · 스냅샷 as-of <span class="tnum">{kstStamp(snap.as_of, now.ms)}</span> <span class="dim">({ago(snap.as_of, now.ms)})</span>
      {/if}
    </span>
  {:else if first}
    <span class="label">{caution.lamp === 'blink' ? '주의' : '주의 · 확인됨'}</span>
    <span class="text" title={first.detail ?? first.title}>
      {#if first.severity}<span class="sev">{say('severity', first.severity)}</span>{/if}
      <span class="title">{first.title}</span>{#if first.detail}<span class="detail">{' — '}{first.detail}</span>{/if}
      {#if first.kind === 'alert' && first.since}<span class="dim tnum">{' · '}{kstStamp(first.since, now.ms)}</span>{/if}
      {#if view.lastKnown}<span class="dim">{' · '}마지막 수신값 포함</span>{/if}
    </span>
    <span class="acts">
      {#if first.retry}
        {@const topic = first.retry}
        <button type="button" class="more" onclick={() => retryTopic(topic)}>다시 시도</button>
      {/if}
      <button type="button" class="more" onclick={openList}>{more > 0 ? `외 ${more}건` : '자세히'}</button>
      {#if caution.lamp === 'blink'}
        <button type="button" class="ack" onclick={() => caution.acknowledge()}>확인</button>
      {/if}
    </span>
  {/if}
</div>
<p class="visually-hidden" aria-live="polite">{announcement}</p>

<style>
  .annun {
    display: flex;
    align-items: center;
    gap: var(--sp-8);
    height: var(--annun-h);
    padding: 0 var(--gutter);
    background: var(--bg);
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-14);
    min-width: 0;
  }

  .lamp {
    flex: none;
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: var(--line2);
  }

  [data-state='nominal'] .lamp {
    background: var(--ok);
  }

  [data-state='blink'] .lamp,
  [data-state='steady'] .lamp {
    background: var(--warn);
  }

  [data-state='blink'] .lamp {
    animation: blink 1.1s steps(1, end) infinite;
  }

  [data-state='blink'],
  [data-state='steady'] {
    background: var(--warn-soft);
  }

  @keyframes blink {
    50% {
      opacity: 0.3;
    }
  }

  /* 라벨 칸 폭 고정 — "확인 중" → "주의 · 확인됨" 으로 바뀌어도 문장 칸의 시작점이 움직이지 않는다(§4.6). */
  .label {
    flex: none;
    width: 88px;
    font-weight: 600;
    color: var(--ink);
    white-space: nowrap;
  }

  .text {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--ink2);
  }

  .sev {
    font-size: var(--fs-12);
    color: var(--warn);
    margin-right: 6px;
  }

  .title {
    color: var(--ink);
  }

  .dim {
    color: var(--ink3);
  }

  .acts {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--sp-8);
  }

  .more,
  .ack {
    flex: none;
    height: 26px;
    padding: 0 10px;
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    white-space: nowrap;
    transition: background var(--dur-hover) var(--ease);
  }

  .more {
    color: var(--ink);
    text-decoration: underline;
    text-decoration-color: var(--line2);
    text-underline-offset: 3px;
  }

  .more:hover {
    background: var(--s2);
  }

  .ack {
    color: var(--ink);
    border: 1px solid var(--warn);
    background: var(--bg);
  }

  .ack:hover {
    background: var(--s1);
  }

  /* 폰: 두 줄 고정(램프·라벨·단추 / 문장) — 상태가 바뀌어도 띠 높이가 같아 아래 화면이 밀리지 않는다. */
  @media (max-width: 760px) {
    .annun {
      display: grid;
      grid-template-columns: auto minmax(0, 1fr) auto;
      grid-template-rows: 30px 22px;
      grid-template-areas:
        'lamp label acts'
        'text text text';
      align-items: center;
      column-gap: var(--sp-8);
      row-gap: 0;
      height: calc(52px + 12px);
      padding: 6px var(--gutter);
    }

    .lamp {
      grid-area: lamp;
    }

    .label {
      grid-area: label;
      width: auto;
    }

    .text {
      grid-area: text;
    }

    .acts {
      grid-area: acts;
    }

    .ack {
      height: 28px;
    }
  }
</style>
