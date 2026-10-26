<script lang="ts">
  /**
   * P-09 비교 모달(§6 — 가운데 720px · 폰 전체 시트). 시장 후보 비교 바구니의 최대 3 러너 후보를 나란히: 등급(러너가 다시 적은 §3-3 —
   * 등급 규칙이 없는 패키지는 검색식 통과 수) · 상태 · 패키지·발견 축 · 시나리오(진입·손절·목표·기다리는 것) · 러너 기준가 · 진입까지 ·
   * 마지막 미진입. 값은 `ui.discover.v1` runner 행 그대로(§17) — 비교 점수·순위·추천을 만들지 않는다. 60일 일봉 · 밸류에이션 · 최근
   * 이벤트는 칸마다 §19 `ui.symbol_quick.v1`(CompareQuickCell). 구 스캔 행 비교(점수 3축·스캔 전략·정합)는 ③(2026-10-14)에서 원천과
   * 함께 없앴다. 바구니는 시장을 섞을 수 있다(키가 제 시장을 들고 있다) — 가격 단위는 시장마다 다르다.
   */
  import type { DiscoverMarket } from '../../data/discover';
  import type { RunnerCandidateRow } from '../../data/runtime';
  import { reasonText } from '../../blank';
  import { demandTopics, desk } from '../../data/client.svelte';
  import { now } from '../../now.svelte';
  import { untrack } from 'svelte';
  import { runnerRows, topicCutOf } from '../../pages/discover/runnerRows.svelte';
  import { discoverState } from '../../pages/discover/state.svelte';
  import { gradeAbsentText, keyMarket, rowKey } from '../../pages/discover/view';
  import { decimalText, distanceCell, markCell } from '../../pages/auto/view';
  import { tip } from '../tooltip.svelte';
  import CompareQuickCell from './CompareQuickCell.svelte';
  import Term from '../../widgets/Term.svelte';
  import Modal from '../Modal.svelte';
  import { overlays, type OverlayEntry } from '../overlay.svelte';

  let { entry }: { entry: OverlayEntry } = $props();

  // 바구니의 시장만 요구한다(페이지 밖에서 열려도 값이 오게).
  const markets = $derived([...new Set(discoverState.compare.map(keyMarket))].filter((m): m is DiscoverMarket => m !== null));
  $effect(() => demandTopics(`p09-${entry.id}`, markets.map((m) => (m === 'KR' ? 'discoverKr' : 'discoverUs'))));

  // 주제는 최근 200건만 — 잘린 시장은 열린 후보 전부를 받는다(바구니의 200건 밖 후보가 '행 없음'이 되지 않게).
  const cutKr = $derived(markets.includes('KR') && topicCutOf(desk.discoverKr.env, 'KR') !== null);
  const cutUs = $derived(markets.includes('US') && topicCutOf(desk.discoverUs.env, 'US') !== null);
  $effect(() => (cutKr ? untrack(() => runnerRows.follow('KR')) : undefined));
  $effect(() => (cutUs ? untrack(() => runnerRows.follow('US')) : undefined));

  const rowsByKey = $derived.by(() => {
    const out = new Map<string, RunnerCandidateRow>();
    for (const market of ['KR', 'US'] as const) {
      for (const row of runnerRows.rows(market) ?? []) out.set(rowKey(market, row), row);
    }
    return out;
  });

  const picked = $derived(discoverState.compare.map((key) => ({ key, market: keyMarket(key), row: rowsByKey.get(key) ?? null })));

  /** 그 시장 러너 원천의 사유(행이 없을 때). */
  function runnerReason(market: DiscoverMarket | null): string | null {
    if (market === null) return null;
    const d = (market === 'KR' ? desk.discoverKr : desk.discoverUs).env?.data ?? null;
    return d ? reasonText(d.runner.blank_reason ?? d.runner.runtime_source.blank_reason, d.runner.runtime_source.status) : null;
  }

  function remove(key: string) {
    discoverState.compare = discoverState.compare.filter((k) => k !== key);
    if (discoverState.compare.length === 0) overlays.close(entry.id);
  }
</script>

<Modal {entry} title="비교 — {picked.length}종목">
  {#snippet subtitle()}<span>시장 후보에서 담은 러너 후보 · 값은 러너 기록 그대로(순위·추천 없음)</span>{/snippet}
  {#if picked.length === 0}
    <p class="blank">비교 바구니가 비어 있다 — 러너 후보 서랍이나 종목 서랍의 [비교에 담기]로 최대 3종목</p>
  {:else}
    <div class="cols" style:--n={picked.length}>
      {#each picked as p (p.key)}
        <section class="col" aria-label={p.row?.name ?? p.key}>
          {#if p.row && p.market}
            {@const r = p.row}
            {@const m = p.market}
            {@const g = r.candidate_grade}
            {@const cur = markCell(r.current, now.ms)}
            <header class="ch">
              <h3>{r.name ?? r.symbol ?? r.instrument_id}</h3>
              <span class="dim mono">{r.symbol ?? r.instrument_id} · {m}</span>
              <button type="button" class="x" onclick={() => remove(p.key)} aria-label="{r.name ?? r.symbol} 비교에서 빼기">빼기</button>
            </header>
            <dl class="kv">
              <div>
                <dt>등급</dt>
                <dd>
                  {#if g === null}
                    <span class="dim">이 응답에 등급 문서 칸이 없음 — 서버 갱신 전 응답</span>
                  {:else if g.kind === 'graded'}
                    {g.grade}{#if g.axes_hit.length} · {#each g.axes_hit as a, i (a)}{i > 0 ? ', ' : ''}<Term domain="axis" code={a} />{/each}{/if}{#if g.a_reachable}<span class="dim"> · A 가능(판정 못 한 축)</span>{/if}
                  {:else if g.kind === 'card'}
                    {g.grade}<span class="dim"> · 러너 일일 후보 기록 카드 · {g.starter_grade ? '진입을 받음' : `진입 등급(${g.admitted_grades}) 밖`}</span>
                  {:else if g.kind === 'screen'}
                    등급 규칙 없는 패키지 <span class="dim">· 검색식 통과 {g.screeners.filter((s) => s.verdict === 'MATCH').length}/{g.screeners.length}</span>
                  {:else}
                    {@const a = gradeAbsentText(g)}
                    <span class="dim" use:tip={a.tip}>{a.text}</span>
                  {/if}
                </dd>
              </div>
              <div><dt>상태</dt><dd><Term domain="candidateState" code={r.state} />{#if r.entry_state} · <Term domain="entryState" code={r.entry_state} />{/if}</dd></div>
              <div><dt>패키지 · 발견 축</dt><dd><span use:tip={`${r.strategy_id}@${r.strategy_version}`}><Term domain="strategy" code={r.strategy_id} /></span> · <Term domain="discoveryAxis" code={r.discovery_axis} /></dd></div>
              <div>
                <dt>셋업</dt>
                <dd class="tnum">
                  {#if r.scenario}
                    E {decimalText(r.scenario.entry)} · H {r.scenario.stop ? decimalText(r.scenario.stop) : '—'} · 목표 {r.scenario.target ? decimalText(r.scenario.target) : '—'}
                    <span class="dim"> · {r.scenario.wait_label}</span>
                  {:else}
                    <span class="dim">셋업 전 — 아직 <Term domain="candidateState" code={r.state} /> 단계</span>
                  {/if}
                </dd>
              </div>
              <div><dt>현재가(러너)</dt><dd class="tnum" use:tip={cur.tip}>{cur.text}{cur.stale ? ' · 낡음' : ''}</dd></div>
              <div>
                <dt>진입까지</dt>
                <dd class="tnum">
                  {#if r.distance}{@const dist = distanceCell(r.distance.entry, r.distance)}<span use:tip={dist.tip}>{dist.text}</span>{:else}<span class="dim">{r.scenario ? '이 조회 모델에는 러너 거리가 없음(세대 10 이전 러너)' : '셋업 전 — E 없음'}</span>{/if}
                </dd>
              </div>
              <div><dt>마지막 미진입</dt><dd><Term domain="noTrade" code={r.last_why_not} /></dd></div>
            </dl>
            {#if r.symbol}<CompareQuickCell market={m} symbol={r.symbol} />{/if}
          {:else}
            <header class="ch">
              <h3 class="mono">{p.key}</h3>
              <button type="button" class="x" onclick={() => remove(p.key)}>빼기</button>
            </header>
            <p class="blank">지금 받은 러너 후보 목록에 이 후보가 없다(닫혔거나 아직 받는 중){runnerReason(p.market) ? ` — ${runnerReason(p.market)}` : ''}</p>
          {/if}
        </section>
      {/each}
    </div>
  {/if}
</Modal>

<style>
  .cols {
    display: grid;
    grid-template-columns: repeat(var(--n), minmax(0, 1fr));
    gap: 16px;
  }

  @media (max-width: 760px) {
    .cols {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  .col {
    display: grid;
    align-content: start;
    gap: 10px;
    min-width: 0;
    padding-top: 10px;
    border-top: 1px solid var(--line);
  }

  .ch {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 2px 8px;
  }

  .ch h3 {
    font-size: var(--fs-16);
    font-weight: 600;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .ch .dim {
    grid-column: 1;
    font-size: var(--fs-12);
  }

  .x {
    grid-column: 2;
    grid-row: 1;
    font-size: var(--fs-12);
    color: var(--ink3);
    background: none;
    border: 1px solid var(--line);
    border-radius: var(--r-chip);
    padding: 2px 8px;
    cursor: pointer;
  }

  .kv {
    display: grid;
    gap: 8px;
    margin: 0;
  }

  .kv div {
    display: grid;
    gap: 2px;
  }

  .kv dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .kv dd {
    margin: 0;
    font-size: var(--fs-14);
    overflow-wrap: anywhere;
  }

  .dim {
    color: var(--ink3);
  }

  .blank {
    font-size: var(--fs-14);
    color: var(--ink3);
  }
</style>
