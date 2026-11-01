<script lang="ts">
  /**
   * O 러너 후보 · 진입선 가까운 순 — 후보 장부(`ui.ai_selection.v1`, DESK-1101-RUN P1-2)의 아직 진입할 수 있는 행(서버 `stage=` 거름:
   * 후보 · AI 선정 · 진입 대기 · 신호 · 주문). 자동매매 › 후보 · 종목 화면과 같은 행 · 같은 칸(`candidateLedger.ts`) — 종목 하나 = 한 줄
   * (셋업 여럿은 서버가 한 행 안에 묶고 앞세운 셋업의 숫자를 싣는다, 2026-11-01 정민님 "SK가스 4줄"). 줄 = 이름 · 단계 · 현재가 · 진입까지 ·
   * 진입가 · 이유 한 줄(서버 문장). 정렬 = 진입가까지 거리 가까운 순(서버 bp, 값 순서만). 머리 = 서버가 센 단계별 수.
   * 2026-11-01 이전에는 러너 목록(`ui.lists.v1` 오늘 후보)과 진입 대기(`ui.runtime_auto.v1` waiting)를 따로 읽어 화면이 묶었다 — 그 두 길은 지웠다.
   * 폰 메인 = 5줄(이름 · 단계 · 진입까지), 전체 12줄은 [전체 보기] 시트. 값이 없는 칸은 비운다.
   */
  import { untrack } from 'svelte';
  import type { AiRow, AiSelectionData } from '../../../data/aiSelection';
  import { requestRuntime } from '../../../data/client.svelte';
  import type { FetchError } from '../../../data/protocol';
  import { analysisPath } from '../../../nav';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { router } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { BRIEF_STAGES, briefMeta, briefRows, ledgerCells } from '../../auto/candidateLedger';
  import Zone from '../Zone.svelte';

  let { market }: { market: BriefMarket } = $props();

  let data = $state.raw<AiSelectionData | null>(null);
  let error = $state<FetchError | null>(null);
  let seq = 0;

  function load() {
    const mine = ++seq;
    const m = market;
    void requestRuntime({ kind: 'aiSelection', market: m, stages: BRIEF_STAGES }).then((outcome) => {
      if (mine !== seq) return;
      if (outcome.kind === 'error') {
        error = outcome.error;
        return;
      }
      error = null;
      if (outcome.env.schema === 'ui.ai_selection.v1' && outcome.env.data.market === m) data = outcome.env.data;
    });
  }

  // 처음 · 시장이 바뀔 때 · 분마다(장부는 요청 때 읽음 — 현재가는 러너 기준가).
  const beat = $derived(Math.floor(now.ms / 60_000));
  $effect(() => {
    void beat;
    void market;
    untrack(load);
  });

  const mine = $derived(data !== null && data.market === market ? data : null);
  const all = $derived(mine ? briefRows(mine.rows) : []);
  const rows = $derived(all.slice(0, 12));
  const meta = $derived.by(() => {
    if (mine === null) return error ? { tone: 'warn' as const, text: '후보 장부를 받지 못함', tip: error.message } : '';
    const text = briefMeta(mine.counts);
    return { tone: 'muted' as const, text, tip: '후보 장부의 단계별 수(서버) — 자동매매 › 후보와 같은 장부, 진입할 수 있는 단계만' };
  });
  const nameOf = (r: AiRow) => r.name ?? r.symbol ?? r.instrument_id;
  const open = (r: AiRow) => (r.symbol ? () => router.navigate(analysisPath(market, r.symbol!)) : undefined);
</script>

<Zone id="O" title="러너 후보 · 진입선 가까운 순" {meta} action={{ href: '/auto/candidates', label: '자동매매 › 후보 →' }}>
  {#snippet body(brief)}
  {#if mine === null}
    {#if error}<p class="tv-gap"><span class="tv-tag">받지 못함</span><span>후보 장부 — {error.message}</span></p>{:else}<SkLines lines={6} />{/if}
  {:else if mine.session === null}
    <p class="tv-mut">후보가 있는 세션 없음{mine.blank_reason ? ` — ${mine.blank_reason}` : ''}</p>
  {:else if rows.length === 0}
    <p class="tv-mut">진입할 수 있는 후보 없음</p>
  {:else if brief}
    {#each rows.slice(0, 5) as r (r.key)}
      {@const c = ledgerCells(r)}
      <PhoneRow
        title={nameOf(r)}
        line={c.stage}
        lineTone={c.hot ? 'accent' : 'plain'}
        value={c.distance}
        note={c.distance ? '진입가까지' : c.current}
        onopen={open(r)}
      />
    {/each}
  {:else}
    <ul class="list">
      {#each rows as r (r.key)}
        {@const c = ledgerCells(r)}
        <li>
          <span class="nm">{#if r.symbol}<button type="button" class="link" onclick={open(r)}>{nameOf(r)}</button>{:else}<span class="name" use:tip={r.name_blank_reason}>{nameOf(r)}</span>{/if}</span>
          <span class="st" class:hot={c.hot} use:tip={r.wait.text}>{c.stage}</span>
          <span class="px r tnum" use:tip={r.current?.blank_reason ?? null}>{c.current ?? '—'}</span>
          <span class="dist r tnum" use:tip={c.entry ? `진입가 ${c.entry}` : (r.entry_blank_reason ?? null)}>{c.distance ? `진입까지 ${c.distance}` : ''}</span>
          <span class="sub">{r.reason_line}{#if c.entry} · <span class="tnum">진입 {c.entry}</span>{/if}</span>
        </li>
      {/each}
    </ul>
    {#if all.length > rows.length}<p class="tv-mut foot">{all.length}종목 중 {rows.length}</p>{/if}
  {/if}
  {/snippet}
</Zone>

<style>
  .list {
    display: grid;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .list li {
    display: grid;
    grid-template-columns: minmax(96px, 1.2fr) auto 88px minmax(96px, auto);
    column-gap: 12px;
    row-gap: 2px;
    align-items: baseline;
    padding: 8px 0;
    border-top: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  .nm {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .st {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .st.hot {
    color: var(--pt);
    font-weight: 600;
  }

  .r {
    text-align: right;
  }

  .dist {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .sub {
    grid-column: 1 / -1;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .link {
    font: inherit;
    font-weight: 600;
    color: inherit;
    text-align: left;
  }

  .link:hover {
    color: var(--pt);
  }

  .name {
    font-weight: 600;
  }

  @media (max-width: 760px) {
    .list li {
      grid-template-columns: minmax(0, 1fr) auto 76px;
    }

    .dist {
      grid-column: 1 / -1;
      grid-row: 2;
      text-align: left;
    }

    .sub {
      grid-row: 3;
    }
  }

  .foot {
    margin: 6px 0 0;
  }
</style>
