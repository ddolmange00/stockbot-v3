<script lang="ts">
  /**
   * 주의 목록 드로어 — 주의 띠 "외 N건"·마스터 경보·요청 수에서 연다(§4.2·§4.3) · TERDIEN 시안 OvCaution(10-19).
   * 요약 한 줄(종류별 수) → 묶음(연결 · 화면 서버 · 프로세스 · 빈 값 · 경보 · 스냅숏 · 요청)마다 램프 머리 + 한 줄 항목(무엇 · 바로 가기).
   * 값 = ui.safety.v1 의 alerts · owner_requests · surface_snapshot · 값 미상 원문, ui.health.v1 표면 서버 상태, ui.runtime_health.v1 프로세스
   * (FIX-1025 E1 — 감독기 · 러너 · 집행기 · 시세 수집기), 변경 스트림 끊김, 조회 실패 관측.
   * [확인]은 이 브라우저에만 기록(서버에 쓰지 않음). 요청 줄 → 시스템 › 요청·알림(P-12 는 거기서).
   */
  import { onMount } from 'svelte';
  import { reasonText } from '../../blank';
  import { retryTopic } from '../../data/client.svelte';
  import { ago, kstStamp } from '../../format';
  import { tabPath } from '../../nav';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import Term from '../../widgets/Term.svelte';
  import { caution, type CautionItem } from '../caution.svelte';
  import Drawer from '../Drawer.svelte';
  import { overlays, type OverlayEntry } from '../overlay.svelte';
  import { requestTitle } from '../requestTitle';
  import { tip } from '../tooltip.svelte';
  import { phone } from '../../pages/auto/phone.svelte';
  import { wordsInText } from './runtimePhone';

  let { entry, focus }: { entry: OverlayEntry; focus: 'all' | 'requests' } = $props();

  const view = $derived(caution.view);
  const data = $derived(view.env?.data ?? null);
  const connection = $derived(view.items.filter((i) => i.kind === 'connection' || i.kind === 'stream'));
  const server = $derived(view.items.filter((i) => i.kind === 'server'));
  const processes = $derived(view.items.filter((i) => i.kind === 'process'));
  const snapshotItems = $derived(view.items.filter((i) => i.kind === 'snapshot'));
  const unknown = $derived(view.items.filter((i) => i.kind === 'unknown'));
  const alerts = $derived(data?.alerts ?? []);
  const reqs = $derived(data?.owner_requests?.items ?? []);
  const snapLive = $derived(data?.surface_snapshot?.status === 'LIVE');
  const total = $derived(connection.length + server.length + processes.length + unknown.length + alerts.length + snapshotItems.length + reqs.length);

  let requestsEl = $state<HTMLElement | null>(null);
  onMount(() => {
    if (focus === 'requests') requestsEl?.scrollIntoView({ block: 'start' });
  });

  function go(path: string) {
    overlays.close(entry.id, false);
    router.navigate(path);
  }
</script>

<Drawer {entry} title="주의">
  {#snippet subtitle()}
    {#if view.status === 'unknown'}운용 상태 확인 중{:else if view.env}<span class="m">{kstStamp(view.env.generated_at, now.ms)}</span>{/if}
  {/snippet}

  <p class="sum">
    <span class="lamp" class:warn={total > 0} class:blink={caution.lamp === 'blink'} aria-hidden="true"></span>
    주의 <b class="m">{total}</b>
    <span class="part">연결 <b class="m">{connection.length}</b> · 서버 <b class="m">{server.length}</b> · 프로세스 <b class="m">{processes.length}</b> · 빠진 값 <b class="m">{unknown.length}</b> · 경보 <b class="m">{alerts.length}</b> · 화면 자료 <b class="m">{snapshotItems.length}</b> · 요청 <b class="m">{reqs.length}</b></span>
    {#if caution.lamp === 'blink'}<button type="button" class="ack" onclick={() => caution.acknowledge()}>모두 확인</button>{/if}
  </p>
  {#if caution.unacked.length}<p class="note">아직 확인 안 한 것 {caution.unacked.length}건</p>{/if}

  {#if view.status !== 'unknown' || data}
    {@render group('연결', connection.length, '연결 정상', 'warn')}
    {#each connection as c, i (`${c.key}:${i}`)}{@render itemRow(c)}{/each}
    {#if connection.length && view.lastKnown}<p class="note">아래는 마지막으로 받은 운용 상태</p>{/if}

    {@render group('화면 서버', server.length, '화면 서버 정상', 'warn')}
    {#each server as c, i (`${c.key}:${i}`)}{@render itemRow(c)}{/each}

    {@render group('프로세스', processes.length, '러너 · 집행기 · 수집기 정상', 'warn')}
    {#each processes as c, i (`${c.key}:${i}`)}{@render itemRow(c)}{/each}

    {@render group('빠진 값', unknown.length, '빠진 값 없음', 'warn')}
    {#each unknown as c, i (`${c.key}:${i}`)}{@render itemRow(c)}{/each}
  {/if}

  {#if !data && view.status === 'unknown'}
    {#each ['경보', '화면 자료', '요청'] as heading (heading)}
      <div class="gh" aria-busy="true"><span class="lamp" aria-hidden="true"></span>{heading}</div>
      <div class="it"><Skeleton width="60%" height="13px" /></div>
    {/each}
  {/if}

  {#if data}
    {@render group('경보', alerts.length, '경보 0', 'warn')}
    {#each alerts as a, i (`${a.code}:${i}`)}
      <div class="it">
        <span class="lamp warn" aria-hidden="true"></span>
        <span class="what">{a.detail ?? '상세 없음'}</span>
        <span class="at m">{#if a.onset}{kstStamp(a.onset, now.ms)}{:else if a.as_of}{kstStamp(a.as_of, now.ms)}{/if}</span>
        <span class="c"><Term domain="alert" code={a.code} />{#if a.severity} · <Term domain="alertSeverity" code={a.severity} />{/if}{#if a.onset} · {ago(a.onset, now.ms)}{a.onset_basis === 'FIRST_SEEN' ? ' · 처음 본 시각' : ''}{/if}</span>
      </div>
    {/each}

    <div class="gh"><span class="lamp {snapLive ? 'ok' : 'warn'}" aria-hidden="true"></span>화면 자료<span class="m mu">{snapshotItems.length}</span></div>
    {#if data.surface_snapshot}
      <div class="it">
        <span class="lamp {snapLive ? 'ok' : 'warn'}" aria-hidden="true"></span>
        <span class="what"><Term domain="status" code={data.surface_snapshot.status} />{#if data.surface_snapshot.as_of} · {kstStamp(data.surface_snapshot.as_of, now.ms)} 기준{/if}</span>
        {#if data.surface_snapshot.blank_reason && snapshotItems.length === 0}<span class="c">{data.surface_snapshot.blank_reason}</span>{/if}
      </div>
    {:else}
      <div class="okline mu">{reasonText(data.blank_reason)}</div>
    {/if}
    {#each snapshotItems as s, i (`${s.key}:${i}`)}<div class="it"><span class="lamp warn" aria-hidden="true"></span><span class="what">{s.title}</span>{#if s.detail}{#if phone.current}<span class="c" use:tip={s.detail}>{wordsInText(s.detail, 'exportSection')}</span>{:else}<span class="c">{s.detail}</span>{/if}{/if}</div>{/each}

    <div bind:this={requestsEl}>
      {@render group('요청', reqs.length, '조치 요청 0', 'warn')}
    </div>
    {#if data.owner_requests === null}
      <div class="okline mu">{reasonText(data.blank_reason)}</div>
    {:else}
      {#each reqs as r, i (`${r.id ?? '#'}:${i}`)}
        <div class="it">
          <span class="lamp warn" aria-hidden="true"></span>
          <span class="what">{requestTitle(r.id, r.title) ?? `제목 없음 — ${reasonText(data.owner_requests.blank_reason)}`}</span>
          <button type="button" class="goto" onclick={() => go(tabPath('system', 'requests'))}>요청·알림 →</button>
          <span class="c">{#if r.severity}<Term domain="severity" code={r.severity} />{/if}{#if r.since}{r.severity ? ' · ' : ''}{kstStamp(r.since, now.ms)}부터{/if}</span>
        </div>
      {/each}
      {#if data.owner_requests.blank_reason && reqs.length === 0}<div class="okline mu">{data.owner_requests.blank_reason}</div>{/if}
    {/if}
  {/if}
</Drawer>

{#snippet group(name: string, n: number, okText: string, tone: 'warn' | 'ok' | 'muted')}
  <div class="gh"><span class="lamp {n ? tone : 'ok'}" aria-hidden="true"></span>{name}<span class="m mu">{n}</span></div>
  {#if n === 0}<div class="okline">{okText}</div>{/if}
{/snippet}

<!-- 연결·화면 서버·빈 값 행 — 다시 물을 수 있는 항목(안전 조회·health)은 [다시 시도] -->
{#snippet itemRow(c: CautionItem)}
  <div class="it">
    <span class="lamp warn" aria-hidden="true"></span>
    <span class="what">{c.title}</span>
    {#if c.retry}
      {@const topic = c.retry}
      <button type="button" class="goto" onclick={() => retryTopic(topic)}>다시 시도</button>
    {/if}
    {#if c.detail}{#if phone.current}<span class="c" use:tip={c.detail}>{wordsInText(c.detail, 'exportSection')}</span>{:else}<span class="c">{c.detail}</span>{/if}{/if}
  </div>
{/snippet}

<style>
  .m {
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
  }
  .mu {
    color: var(--ink3);
  }
  .sum {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 10px;
    margin: 0;
    padding: 0 0 10px;
    border-bottom: 1px solid var(--line);
    font-size: 14px;
    font-weight: 500;
  }
  .sum .part {
    font-size: 13px;
    font-weight: 400;
    color: var(--ink2);
  }
  .ack {
    margin-left: auto;
    height: 28px;
    padding: 0 12px;
    border: 1px solid var(--warn);
    border-radius: 6px;
    background: none;
    font: inherit;
    font-size: 13px;
    color: var(--ink);
    cursor: pointer;
  }
  .lamp {
    display: inline-block;
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--line2);
  }
  .lamp.ok {
    background: var(--ok);
  }
  .lamp.warn {
    background: var(--warn);
  }
  .lamp.blink {
    animation: cd-blink 1.1s steps(2, jump-none) infinite;
  }
  @keyframes cd-blink {
    50% {
      opacity: 0.25;
    }
  }
  .gh {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 14px;
    padding: 0 0 6px;
    border-bottom: 1px solid var(--line);
    font-size: 13px;
    font-weight: 600;
  }
  .gh .m {
    margin-left: auto;
    font-weight: 500;
  }
  .okline {
    padding: 6px 0;
    font-size: 12.5px;
    color: var(--ink2);
    border-bottom: 1px solid var(--line);
  }
  .it {
    display: grid;
    grid-template-columns: 8px minmax(0, 1fr) auto;
    align-items: baseline;
    gap: 2px 10px;
    padding: 7px 0;
    border-bottom: 1px solid var(--line);
    font-size: 13px;
  }
  .it .what {
    color: var(--ink);
    overflow-wrap: anywhere;
  }
  .it .c {
    grid-column: 2 / 4;
    font-size: 12px;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }
  .it .at {
    font-size: 12px;
    color: var(--ink3);
  }
  .goto {
    padding: 0;
    border: 0;
    background: none;
    font: inherit;
    font-size: 12.5px;
    color: var(--ink2);
    cursor: pointer;
    white-space: nowrap;
  }
  .goto:hover {
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .goto:focus-visible,
  .ack:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }
  .note {
    margin: 6px 0 0;
    font-size: 12px;
    color: var(--ink3);
  }
  @media (prefers-reduced-motion: reduce) {
    .lamp.blink {
      animation: none;
    }
  }
  /* 폰(정민님 10-26 폰 문법) — 글자 13px 하한(12 · 12.5px 칸), 묶음 머리 15px, [모두 확인] · [요청·알림 →] · [다시 시도] 44px. 구획 코드는 사전 말(원문은 툴팁). */
  @media (max-width: 760px) {
    .sum {
      font-size: 15px;
    }
    .sum .part {
      font-size: 14px;
    }
    .ack {
      height: 44px;
      font-size: 15px;
    }
    .gh {
      margin-top: 18px;
      font-size: 15px;
    }
    .okline,
    .note,
    .it .c,
    .it .at {
      font-size: 13px;
    }
    .it {
      padding: 10px 0;
      font-size: 15px;
    }
    .goto {
      min-height: 44px;
      font-size: 14px;
    }
  }
</style>
