<script lang="ts">
  /**
   * H 후보 요약 — ui.candidate_row.v1(view=top5) 시장별 `runner`: 러너가 지금 연 후보(runtime.sqlite, 서버 순서 = 최근 발굴 먼저)와
   * 러너가 정한 등급(§3-3 원문). 구 Python 표시 스캔은 퇴역(두 시장 scan = null, 사유는 시장의 blank_reason) — 그 순위·점수는 그리지 않는다.
   * 행 → 러너 후보 서랍, "전체 →" = 시장 후보 페이지. 화면은 순위를 매기지 않고 서버가 준 앞 5행만 그린다.
   */
  import { desk } from '../../../data/client.svelte';
  import type { CandidateMarket, CandidateRunner, Market } from '../../../data/briefing';
  import { ago, kstStamp } from '../../../format';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { overlays } from '../../../shell/overlay.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import SkTable from '../../../widgets/skeleton/SkTable.svelte';
  import Absent from '../../../widgets/state/Absent.svelte';
  import Blank from '../../../widgets/state/Blank.svelte';
  import Skeleton from '../../../widgets/state/Skeleton.svelte';
  import Term from '../../../widgets/Term.svelte';
  import { ZONES, zoneMeta, type ZoneId } from '../board';
  import RowDefects from '../RowDefects.svelte';
  import TopicBody from '../TopicBody.svelte';
  import { entriesText, textField, type ZoneLine } from '../view';
  import Zone from '../Zone.svelte';

  let { market, folded, ontoggle }: { market: BriefMarket; folded?: boolean; ontoggle?: () => void } = $props();

  const ID: ZoneId = 'H';
  const MARKET_LABEL: Record<Market, string> = { KR: '국장', US: '미장' };
  /** 칸 폭 3/12 에서도 말줄임 없이 — 행 = 두 줄(종목명 위 · 러너 상태 아래). 골격 행 높이도 같은 두 줄 높이. */
  const ROW_H = '46px';
  const COLUMNS = [{ label: '종목 · 러너 상태' }, { label: '등급', width: '40px' }];
  const topic = $derived(desk.candidates);
  const markets = $derived<Market[]>(market === 'all' ? ['KR', 'US'] : [market]);

  const meta = $derived.by((): ZoneLine | string => {
    const env = topic.env;
    if (!env) return zoneMeta(ZONES[ID]);
    const runners = markets.map((m) => env.data.markets[m]?.runner ?? null);
    const ready = runners.every((r) => r !== null && r.runtime_source.status === 'READY');
    const asOf = runners.map((r) => r?.runtime_source.as_of ?? null).filter((s): s is string => s !== null).sort().at(-1) ?? null;
    const reason = runners.map((r) => r?.blank_reason ?? r?.runtime_source.blank_reason ?? null).find((x) => x !== null) ?? null;
    const text = asOf ? `러너 ${kstStamp(asOf, now.ms)} (${ago(asOf, now.ms)})` : '러너 기록 시각 없음';
    // 사유 전문은 툴팁으로 — 머리 줄에는 짧은 말만(2026-10-11 D1, 같은 사유가 머리·국장·미장에 세 번 나오던 것).
    return { tone: ready && asOf ? 'ok' : 'muted', text: ready || !reason ? text : `${text} · 러너 준비 안 됨`, tip: reason ? `${text} · ${reason}` : text };
  });

  /** 열린 후보 수 — 레인 합(서버 값). 레인이 없으면 null. */
  function openCount(r: CandidateRunner): number | null {
    return r.lanes === null ? null : r.lanes.reduce((n, l) => n + l.count, 0);
  }

  /** 등급 칸 — 러너가 게시한 등급 블록의 `grade` 원문(없으면 —, 사유는 툴팁의 원문 키·값). */
  function gradeText(g: Readonly<Record<string, unknown>> | null): string {
    return (g === null ? null : textField(g, 'grade')) ?? '—';
  }

  function gradeTip(g: Readonly<Record<string, unknown>> | null): string | null {
    return g === null ? null : entriesText(g, 200);
  }

  function retiredNote(c: CandidateMarket): string | null {
    return c.scan === null ? c.blank_reason : null;
  }
</script>

<Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle} action={{ href: '/discover/candidates', label: '전체 →' }}>
  <div class="stack">
    {#each markets as m (m)}
      <div class="group">
        {#if market === 'all'}<p class="sub">{MARKET_LABEL[m]}</p>{/if}
        <TopicBody state={topic} topic="candidates">
          {#snippet skeleton()}
            <p class="line"><span>러너 열린 후보</span><Skeleton width="36px" height="12px" /></p>
            <SkTable caption="{MARKET_LABEL[m]} 러너 후보" columns={COLUMNS} rows={5} rowHeight={ROW_H} />
            <p class="foot" aria-hidden="true"><Skeleton width="min(180px, 70%)" height="10px" /></p>
          {/snippet}
          {#snippet children(env)}
            {@const c = env.data.markets[m]}
            {@const r = c?.runner ?? null}
            {#if c === null || r === null}
              <div>
                <Blank reason={c?.blank_reason ?? env.data.blank_reason ?? `${MARKET_LABEL[m]} 러너 후보 구획 없음`} compact />
              </div>
            {:else}
              {@const open = openCount(r)}
              <p class="line">
                <span use:tip={r.runtime_source.blank_reason}>러너 열린 후보</span>
                <b class="tnum">{open ?? '—'}</b>
              </p>
              <div class="rows">
                {#if r.rows === null}
                  <Absent what="{MARKET_LABEL[m]} 러너 후보" reason={r.blank_reason ?? r.runtime_source.blank_reason} short={r.runtime_source.status === 'READY' ? null : '러너 준비 안 됨'} />
                {:else if r.rows.length === 0}
                  <p class="none">열린 후보 없음</p>
                {:else}
                  <table>
                    <caption class="visually-hidden">{MARKET_LABEL[m]} 러너 후보 — 최근 발굴 먼저</caption>
                    <thead>
                      <tr>{#each COLUMNS as col (col.label)}<th scope="col" style:width={col.width}>{col.label}</th>{/each}</tr>
                    </thead>
                    <tbody>
                      {#each r.rows as row (row.candidate_id)}
                        <tr>
                          <td class="name" style:height={ROW_H}>
                            <button
                              type="button"
                              class="link"
                              onclick={(e) => overlays.open('drawer', { type: 'runtimeCandidate', id: row.candidate_id }, { returnFocus: e.currentTarget })}
                              use:tip={`${row.name ?? row.symbol ?? row.instrument_id} · ${row.symbol ?? row.instrument_id}${row.blank_reason ? ` — ${row.blank_reason}` : ''}`}
                              >{row.name ?? row.symbol ?? row.instrument_id}</button
                            >
                            <span class="strat"><Term domain="candidateState" code={row.state} />{#if row.entry_state} · <Term domain="entryState" code={row.entry_state} />{/if}</span>
                          </td>
                          <td class="grade" use:tip={gradeTip(row.candidate_grade)}>{gradeText(row.candidate_grade)}</td>
                        </tr>
                      {/each}
                    </tbody>
                  </table>
                {/if}
              </div>
              <p class="foot">
                최근 발굴 먼저{r.rows_total_count !== null && r.rows !== null ? ` · ${r.rows.length}/${r.rows_total_count}` : ''}
                {#if retiredNote(c)}<span class="dim" use:tip={retiredNote(c)}> · 구 스캔 퇴역</span>{/if}
              </p>
              <RowDefects defects={c.row_defects} cuts={c.list_cuts} />
            {/if}
          {/snippet}
        </TopicBody>
      </div>
    {/each}
  </div>
</Zone>

<style>
  .stack,
  .group {
    display: grid;
    gap: 10px;
    min-width: 0;
  }

  .sub {
    height: 18px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .line {
    display: flex;
    flex-wrap: nowrap;
    align-items: center;
    gap: 8px;
    height: var(--kv-row-h);
    min-width: 0;
    overflow: hidden;
    font-size: var(--fs-13);
    color: var(--ink3);
    white-space: nowrap;
  }

  .line > * {
    flex: none;
  }

  .foot {
    min-height: 36px;
    font-size: var(--fs-12);
    line-height: 18px;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .line b {
    font-weight: 600;
    color: var(--ink);
  }

  .none {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  /* 표가 있을 때만 골격 높이 — 후보가 없거나 못 읽으면 빈 칸을 남기지 않는다. */
  .rows {
    min-width: 0;
  }

  .rows:has(table) {
    min-height: calc(var(--row-h) + 46px * 5);
  }

  table {
    width: 100%;
    border-collapse: collapse;
    table-layout: fixed;
  }

  th,
  td {
    padding: 4px 6px;
    text-align: left;
    vertical-align: middle;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
    overflow-wrap: anywhere;
  }

  th {
    height: var(--row-h);
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
  }

  tbody tr:last-child td {
    border-bottom: 0;
  }

  .link {
    display: block;
    max-width: 100%;
    color: var(--ink);
    text-align: left;
    line-height: 18px;
  }

  .link:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .grade {
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .strat {
    display: block;
    font-size: var(--fs-12);
    line-height: 16px;
    color: var(--ink2);
  }

  .dim {
    color: var(--ink3);
  }
</style>
