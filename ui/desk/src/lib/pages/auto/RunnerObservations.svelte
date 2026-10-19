<script lang="ts">
  /**
   * 러너 관측 — 지금(정합 4, `ui.runtime_observations.v1`): 러너가 틱마다 보지만 커밋하지 않는 값.
   * - 추가 매수 차단 · 사람 확인 필요 = 러너가 마지막으로 적은 "지금 집합"(없음 = 러너가 없음을 적음, 아직 기록 없음 = 읽은 기간에 적은 적 없음).
   * - 이 세션의 유니버스 제외 · 건너뛴 계획 초안(항목마다 가장 새 사유) · 계좌 메모(모의 · 실거래) · 생산자 거부 · 국장 하한.
   * 값은 러너의 말 그대로 — 코드는 용어집 말로, 원문은 툴팁. 화면은 판정·점수를 만들지 않는다. 1분 박자로 다시 읽는다.
   */
  import { requestRuntime } from '../../data/client.svelte';
  import type { ObservationRow, ObservationsData } from '../../data/observations';
  import type { FetchError } from '../../data/protocol';
  import type { RuntimeMarket } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Section from './Section.svelte';

  let { market }: { market: RuntimeMarket } = $props();

  let data = $state.raw<ObservationsData | null>(null);
  let error = $state.raw<FetchError | null>(null);
  let pending = $state(false);
  let seq = 0;
  const REFRESH_MS = 60_000;
  /** 한 칸에 펼쳐 두는 행 수 — 나머지는 접어 둔다(행을 지우지 않는다). */
  const SHOWN = 6;

  function load() {
    const mine = ++seq;
    pending = true;
    void requestRuntime({ kind: 'observations', market }).then((outcome) => {
      if (mine !== seq) return;
      pending = false;
      if (outcome.kind === 'error') {
        // 지난 판독을 지금처럼 남기지 않는다.
        data = null;
        error = outcome.error;
        return;
      }
      error = null;
      if (outcome.env.schema === 'ui.runtime_observations.v1' && outcome.env.data.market === market) data = outcome.env.data;
    });
  }

  const beat = $derived(`${market}|${Math.floor(now.ms / REFRESH_MS)}`);
  $effect(() => {
    void beat;
    load();
  });

  const who = (r: ObservationRow) => r.name ?? r.instrument ?? r.subject ?? r.account ?? '—';
  const codes = (r: ObservationRow) => r.codes.map((c) => say('runnerObsCode', c, c)).join(' · ');
  const when = (r: ObservationRow) => (r.at ? kstStamp(r.at, now.minute) : '시각 없음');
  const tipOf = (r: ObservationRow) => [r.detail, r.account ? `계좌 ${r.account}` : null, r.subject, r.tick_seq !== null ? `틱 ${r.tick_seq}` : null].filter(Boolean).join(' · ') || null;

  const newest = $derived(data?.recent[0]?.at ?? null);
  const counts = $derived(data?.recorder?.counts ?? null);
  const failures = $derived(typeof counts?.failures === 'number' ? counts.failures : 0);
  const meta = $derived.by(() => {
    if (!data) return null;
    if (failures > 0) {
      const lost = typeof counts?.lost_rows === 'number' ? counts.lost_rows : '—';
      const last = typeof counts?.last_error === 'string' ? counts.last_error : '사유 없음';
      return { tone: 'warn' as const, text: `기록기 쓰기 실패 ${failures}회 · 잃은 행 ${lost}`, tip: `마지막 오류 — ${last}` };
    }
    const parts = [data.session ? `세션 ${data.session}` : null, newest ? `마지막 기록 ${kstStamp(newest, now.minute)}` : null].filter(Boolean);
    return parts.length ? { tone: 'muted' as const, text: parts.join(' · ') } : null;
  });
</script>

{#snippet rowsOf(items: ObservationRow[])}
  <ul class="rows">
    {#each items.slice(0, SHOWN) as r, i (`${r.kind}-${r.subject ?? ''}-${r.instrument ?? ''}-${r.account ?? ''}-${i}`)}
      <li use:tip={tipOf(r)}><b>{who(r)}</b> <span>{codes(r) || say('runnerObs', r.kind, r.kind)}</span> <span class="dim">{when(r)}</span></li>
    {/each}
  </ul>
  {#if items.length > SHOWN}
    <details class="more">
      <summary>나머지 {items.length - SHOWN}건</summary>
      <ul class="rows">
        {#each items.slice(SHOWN) as r, i (`more-${r.kind}-${r.subject ?? ''}-${r.instrument ?? ''}-${i}`)}
          <li use:tip={tipOf(r)}><b>{who(r)}</b> <span>{codes(r) || say('runnerObs', r.kind, r.kind)}</span> <span class="dim">{when(r)}</span></li>
        {/each}
      </ul>
    </details>
  {/if}
{/snippet}

{#snippet setOf(items: ObservationRow[] | null)}
  {#if items === null}
    <span class="dim" use:tip={'읽은 기간에 러너가 이 집합을 한 번도 적지 않았다 — 없음과 다르다'}>아직 기록 없음 — 읽은 기간에 러너가 적은 적 없음</span>
  {:else if items.length === 0}
    <span class="dim">없음</span>
  {:else}
    {@render rowsOf(items)}
  {/if}
{/snippet}

<Section dense id="{market}-zo" title="러너 관측" {meta}>
  {#if error && !data}
    <ErrorState {error} {pending} onretry={load} compact />
  {:else if !data}
    <p class="dim">{pending ? '읽는 중' : '러너 관측 없음'}</p>
  {:else if !data.now}
    <p class="dim">{data.blank_reason ?? '러너 관측 없음'}</p>
  {:else}
    {@const n = data.now}
    <dl class="obs">
      <div><dt>추가 매수 차단</dt><dd>{@render setOf(n.add_blocks)}</dd></div>
      <div><dt>사람 확인 필요</dt><dd>{@render setOf(n.escalations)}</dd></div>
      <div>
        <dt>유니버스 제외{#if data.session}<span class="dim"> · {data.session}</span>{/if}</dt>
        <dd>{#if n.universe_excluded.length}{@render rowsOf(n.universe_excluded)}{:else}<span class="dim">없음</span>{/if}</dd>
      </div>
      <div>
        <dt>건너뛴 계획 초안</dt>
        <dd>{#if n.skipped_drafts.length}{@render rowsOf(n.skipped_drafts)}{:else}<span class="dim">없음</span>{/if}</dd>
      </div>
      {#if n.accounts.length}<div><dt>계좌</dt><dd>{@render rowsOf(n.accounts)}</dd></div>{/if}
      {#if n.refusals.length}<div><dt>생산자 거부</dt><dd>{@render rowsOf(n.refusals)}</dd></div>{/if}
      {#if n.floors.length}<div><dt>국장 하한</dt><dd>{@render rowsOf(n.floors)}</dd></div>{/if}
    </dl>
    {#if data.read.truncated > 0 || data.read.unreadable.length}
      <p class="dim" use:tip={data.read.unreadable.map((u) => `${u.file}: ${u.reason}`).join('\n') || null}>
        기록 파일 {data.read.files}개 · 잘린 마지막 메시지 {data.read.truncated}개 무시{#if data.read.unreadable.length} · 읽지 못한 파일 {data.read.unreadable.length}개{/if}
      </p>
    {/if}
  {/if}
</Section>

<style>
  .obs {
    display: grid;
    gap: 0;
    min-width: 0;
  }

  .obs > div {
    display: grid;
    grid-template-columns: minmax(96px, 9em) minmax(0, 1fr);
    column-gap: 12px;
    min-width: 0;
    padding: 4px 0;
    border-bottom: 1px solid var(--line);
  }

  dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  dd {
    min-width: 0;
    margin: 0;
    font-size: var(--fs-12);
  }

  .rows {
    display: grid;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .rows li {
    overflow-wrap: anywhere;
  }

  .dim {
    color: var(--ink3);
  }

  .more summary {
    font-size: var(--fs-12);
    color: var(--ink3);
    cursor: pointer;
  }

  @container (max-width: 420px) {
    .obs > div {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>
