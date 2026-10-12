<script lang="ts">
  /**
   * 주의 목록 드로어 — 주의 띠 "외 N건"·마스터 경보·요청 수에서 연다(§4.2·§4.3).
   * ui.safety.v1 의 alerts · owner_requests · surface_snapshot · 값 미상 원문, ui.health.v1 표면 서버 상태,
   * 변경 스트림 끊김, 조회 실패 관측만 적는다. 조치 요청 상세 모달(P-12)은 단계 6에서 연결한다.
   */
  import { reasonText } from '../../blank';
  import Term from '../../widgets/Term.svelte';
  import { onMount } from 'svelte';
  import { retryTopic } from '../../data/client.svelte';
  import { ago, kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import { caution, type CautionItem } from '../caution.svelte';
  import Drawer from '../Drawer.svelte';
  import type { OverlayEntry } from '../overlay.svelte';

  let { entry, focus }: { entry: OverlayEntry; focus: 'all' | 'requests' } = $props();

  const view = $derived(caution.view);
  const data = $derived(view.env?.data ?? null);
  const connection = $derived(view.items.filter((i) => i.kind === 'connection' || i.kind === 'stream'));
  const server = $derived(view.items.filter((i) => i.kind === 'server'));
  const snapshotItems = $derived(view.items.filter((i) => i.kind === 'snapshot'));
  const unknown = $derived(view.items.filter((i) => i.kind === 'unknown'));

  let requestsEl = $state<HTMLElement | null>(null);
  onMount(() => {
    if (focus === 'requests') requestsEl?.scrollIntoView({ block: 'start' });
  });
</script>

<Drawer {entry} title="주의 목록">
  {#snippet subtitle()}
    {#if view.status === 'unknown'}
      안전 조회 모델 확인 중
    {:else}
      {view.items.length}건 · 미확인 {caution.unacked.length}건
      {#if view.env}· 안전 상태 생성 {kstStamp(view.env.generated_at, now.ms)}{/if}
    {/if}
  {/snippet}

  <!-- 폰에서는 주의 띠를 접고 마스터 경보(!)만 두므로, 띠의 [확인]을 여기서도 한다(PC 도 같은 동작). -->
  {#if caution.lamp === 'blink'}
    <p class="ackrow"><button type="button" class="ack" onclick={() => caution.acknowledge()}>모두 확인</button></p>
  {/if}

  {#if connection.length}
    <section>
      <h3>연결</h3>
      <ul>
        {#each connection as c, i (`${c.key}:${i}`)}{@render itemRow(c)}{/each}
      </ul>
      {#if view.lastKnown}<p class="note">아래 항목은 마지막으로 받은 안전 조회 모델입니다.</p>{/if}
    </section>
  {/if}

  {#if server.length}
    <section>
      <h3>표면 서버</h3>
      <ul>
        {#each server as c, i (`${c.key}:${i}`)}{@render itemRow(c)}{/each}
      </ul>
    </section>
  {/if}

  {#if unknown.length}
    <section>
      <h3>값 없음(서버 null)</h3>
      <ul>
        {#each unknown as c, i (`${c.key}:${i}`)}{@render itemRow(c)}{/each}
      </ul>
    </section>
  {/if}

  {#if !data && view.status === 'unknown'}
    <!-- 로딩 골격 = 아래 세 절과 같은 제목·행 높이(§4.6) -->
    {#each ['경보', '표면 스냅샷', '조치 요청'] as heading (heading)}
      <section aria-busy="true">
        <h3>{heading}</h3>
        <ul>
          <li class="row"><Skeleton width="42%" height="14px" /><Skeleton width="68%" height="12px" /></li>
        </ul>
      </section>
    {/each}
  {/if}

  {#if data}
    <section>
      <h3>경보 <span class="n">{data.alerts.length}</span></h3>
      {#if data.alerts.length}
        <ul>
          {#each data.alerts as a, i (`${a.code}:${i}`)}
            <li class="row">
              <span class="t">
                <span class="code"><Term domain="alert" code={a.code} /></span>{#if a.severity}<span class="sev"><Term domain="alertSeverity" code={a.severity} /></span>{/if}
                {#if a.onset}
                  <span class="at tnum">발생 {kstStamp(a.onset, now.ms)} ({ago(a.onset, now.ms)}){a.onset_basis === 'FIRST_SEEN' ? ' · 처음 본 시각' : ''}</span>
                {:else}
                  <span class="at tnum">{a.as_of ? `${kstStamp(a.as_of, now.ms)} (${ago(a.as_of, now.ms)})` : '기준 시각 없음'}</span>
                {/if}
              </span>
              <span class="d">{a.detail ?? '상세 없음'}</span>
            </li>
          {/each}
        </ul>
      {:else}
        <p class="none">경보 0건</p>
      {/if}
    </section>

    <section>
      <h3>표면 스냅샷</h3>
      {#if data.surface_snapshot}
        <dl class="kv">
          <div><dt>상태</dt><dd><Term domain="status" code={data.surface_snapshot.status} /></dd></div>
          <div>
            <dt>as-of</dt>
            <dd class="tnum">
              {#if data.surface_snapshot.as_of}{kstStamp(data.surface_snapshot.as_of, now.ms)} ({ago(data.surface_snapshot.as_of, now.ms)}){:else}—{/if}
            </dd>
          </div>
          <div><dt>나이(생성 시)</dt><dd class="tnum">{data.surface_snapshot.age_sec ?? '—'}{data.surface_snapshot.age_sec !== null ? '초' : ''}</dd></div>
        </dl>
        {#if data.surface_snapshot.blank_reason}<Blank reason={data.surface_snapshot.blank_reason} compact />{/if}
      {:else}
        <Blank reason={data.blank_reason} compact />
      {/if}
      {#each snapshotItems as s, i (`${s.key}:${i}`)}<p class="note warn-t">{s.title}{s.detail ? ` — ${s.detail}` : ''}</p>{/each}
    </section>

    <section bind:this={requestsEl}>
      <h3>
        조치 요청
        {#if data.owner_requests}
          <span class="n">열림 {data.owner_requests.open ?? '—'} · 주의 {data.owner_requests.attention ?? '—'}</span>
        {/if}
      </h3>
      {#if data.owner_requests === null}
        <Blank reason={data.blank_reason} compact />
      {:else if data.owner_requests.items.length}
        <ul>
          {#each data.owner_requests.items as r, i (`${r.id ?? '#'}:${i}`)}
            <li class="row">
              <span class="t">{r.title ?? `제목 없음 — ${reasonText(data.owner_requests.blank_reason)}`}</span>
              <span class="d">
                <span class="mono">{r.id ?? 'id 없음'}</span>
                {#if r.severity}· <span class="mono">{r.severity}</span>{/if}
                {#if r.since}· {kstStamp(r.since, now.ms)} 부터{/if}
              </span>
            </li>
          {/each}
        </ul>
      {:else}
        <p class="none">목록 0건{data.owner_requests.blank_reason ? ` — ${data.owner_requests.blank_reason}` : ''}</p>
      {/if}
    </section>
  {/if}

  {#snippet footer()}
    확인(주의 띠의 [확인])은 이 브라우저에만 기록됩니다 — 서버에 쓰지 않습니다. 조치 요청 상세(P-12)는 단계 6.
  {/snippet}
</Drawer>

<!-- 연결·표면 서버·값 미상 행 — 다시 물을 수 있는 항목(안전 조회·health)은 [다시 시도] -->
{#snippet itemRow(c: CautionItem)}
  <li class="row warn">
    <span class="t">
      {c.title}
      {#if c.retry}
        {@const topic = c.retry}
        <button type="button" class="retry" onclick={() => retryTopic(topic)}>다시 시도</button>
      {/if}
    </span>
    <span class="d">{c.detail}</span>
  </li>
{/snippet}

<style>
  .ackrow {
    display: flex;
    justify-content: flex-end;
    margin-bottom: 12px;
  }

  .ack {
    min-height: 40px;
    padding: 0 14px;
    border: 1px solid var(--warn);
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink);
    background: var(--bg);
  }

  section + section {
    margin-top: 24px;
  }

  h3 {
    display: flex;
    align-items: baseline;
    gap: 8px;
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
    margin-bottom: 8px;
  }

  .n {
    font-weight: 400;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  ul {
    border-top: 1px solid var(--line);
  }

  .row {
    display: grid;
    gap: 2px;
    padding: 10px 0;
    border-bottom: 1px solid var(--line);
  }

  .row.warn .t {
    color: var(--ink);
  }

  .t {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 8px;
    font-size: var(--fs-14);
    color: var(--ink);
  }

  .d {
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .code {
    font-size: var(--fs-13);
  }

  .sev {
    font-size: var(--fs-12);
    color: var(--ink);
    font-weight: 600;
  }

  .at {
    margin-left: auto;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .retry {
    margin-left: auto;
    height: 26px;
    padding: 0 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink);
    transition: background var(--dur-hover) var(--ease);
  }

  .retry:hover {
    background: var(--s2);
  }

  .none,
  .note {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .note {
    margin-top: 8px;
  }

  .warn-t {
    color: var(--ink);
  }

  .kv {
    display: grid;
    gap: 4px;
    margin: 0 0 8px;
    font-size: var(--fs-14);
  }

  .kv div {
    display: grid;
    grid-template-columns: 96px minmax(0, 1fr);
    gap: 8px;
  }

  .kv dt {
    color: var(--ink3);
  }

  .kv dd {
    margin: 0;
    color: var(--ink);
  }
</style>
