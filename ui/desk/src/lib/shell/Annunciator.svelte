<script lang="ts">
  import { say } from '../glossary';
  /**
   * 주의 띠 — plan/UI.md §4.3 (ML-076). 상단 바 바로 아래 레이아웃 안의 한 줄(패널을 덮지 않음).
   * 2026-10-14 D5 가: 띠는 매매·화면 신선도에 걸린 항목(`onBand` — 연결·스트림 끊김 · 화면 데이터 낡음 · 위험 경보)이 있을 때만 그린다.
   * 이상 = 호박 램프 + 원인 한 문장 + [확인] · 확인 뒤 = 고정 호박 · 해소 = 띠 없음. 여러 건이면 "외 N건" → 주의 목록 드로어.
   * 평상(경보 0 · 조치 요청 수 · 스냅샷 시각)과 정보성 경보는 띠 없이 상단 바 마스터 경보(!)·요청 수(누르면 같은 주의 목록) — 매 페이지 맨 위
   * 한 줄을 비운다. 항목은 caution.svelte.ts(ui.safety.v1 · ui.health.v1 · 스트림 · 조회 실패 관측)만. 스크린리더 알림(aria-live)은 모든 항목 그대로.
   */
  import { retryTopic } from '../data/client.svelte';
  import { kstStamp } from '../format';
  import { now } from '../now.svelte';
  import { caution, type CautionItem } from './caution.svelte';
  import { overlays } from './overlay.svelte';

  const view = $derived(caution.view);
  const band = $derived(caution.band);
  const first = $derived<CautionItem | null>(caution.unacked.find((i) => band.includes(i)) ?? band[0] ?? null);
  const more = $derived(Math.max(0, view.items.length - 1));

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

{#if view.status === 'caution' && first}
<div class="annun" data-state={caution.lamp} role="region" aria-label="주의 띠">
  <span class="lamp" aria-hidden="true"></span>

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
</div>
{/if}
<p class="visually-hidden" aria-live="polite">{announcement}</p>

<style>
  .annun {
    display: flex;
    align-items: center;
    gap: var(--sp-8);
    min-height: var(--annun-h);
    padding: 6px var(--gutter);
    box-sizing: border-box;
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

  [data-state='blink'] .lamp,
  [data-state='steady'] .lamp {
    background: var(--warn);
  }

  [data-state='blink'] .lamp {
    animation: blink 1.1s steps(1, end) infinite;
  }

  /* 옅은 호박 = 불투명 바탕 위에 겹친다 — 머리가 고정이라 아래로 지나가는 내용이 비치지 않게. */
  [data-state='blink'],
  [data-state='steady'] {
    background: var(--s2); /* 규약 ①: 신호색은 점·막대에만 — 띠 면은 무채색, 경고는 점과 글자가 말한다(2026-10-12) */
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

  /* 원인 문장은 말줄임 없이 줄을 바꾼다(대표님 규칙 — 예외 없음). 띠가 높아지면 App 이 --masthead-h 를 실제 높이로 고친다. */
  .text {
    flex: 1 1 auto;
    min-width: 0;
    line-height: 1.45;
    overflow-wrap: anywhere;
    color: var(--ink2);
  }

  .sev {
    font-size: var(--fs-12);
    color: var(--ink);
    font-weight: 600;
    margin-right: 6px;
  }

  /* 경고 색은 점에만(규약 ① 규칙 1) — 글자는 잉크, 띠 면은 무채색. */
  .sev::before {
    content: '';
    display: inline-block;
    width: 8px;
    height: 8px;
    margin-right: 6px;
    border-radius: 50%;
    background: var(--warn);
    vertical-align: 1px;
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

  /* 폰: 띠를 접는다(2026-09-28 대표님 — 고정 머리 안의 두 줄 띠가 페이지·섹션 제목을 덮음, 주의 문구 최소화).
     상태는 상단 바 오른쪽 마스터 경보(!) 하나로 — 누르면 주의 목록 드로어(모두 확인 포함). 스크린리더 알림(aria-live)은 그대로. */
  @media (max-width: 760px) {
    .annun {
      display: none;
    }
  }
</style>
