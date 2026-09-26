<script lang="ts">
  /**
   * P-09 비교 모달(§6 — 가운데 720px · 폰 전체 시트). 시장 후보 비교 바구니의 최대 3종목을 나란히: 등급·근거 축 · 점수 3축 ·
   * 스캔 전략 → 유력 진입 전략 · 핵심 레벨 · 현재가 · 시나리오 정합 · 러너 상태 · 논지 상태. 값은 `ui.discover.v1` 행 그대로(§17) —
   * 비교 점수·순위·추천을 만들지 않는다. 60일 정규화 가격 · 밸류에이션 · 최근 이벤트는 서버가 선언한 계약 공백 줄
   * (종목 요약 조회 모델과 합류 뒤). 바구니는 시장을 섞을 수 있다(행이 제 시장을 들고 있다) — 가격 단위는 시장마다 다르다.
   */
  import type { DiscoverMarket, Gap, ScanRow } from '../../data/discover';
  import { demandTopics, desk } from '../../data/client.svelte';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { discoverState } from '../../pages/discover/state.svelte';
  import { priceText, primaryRunner, rowKey, scoreText } from '../../pages/discover/view';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import CompareQuickCell from './CompareQuickCell.svelte';
  import Term from '../../widgets/Term.svelte';
  import Modal from '../Modal.svelte';
  import { overlays, type OverlayEntry } from '../overlay.svelte';

  let { entry }: { entry: OverlayEntry } = $props();

  // 바구니의 시장만 요구한다(페이지 밖에서 열려도 값이 오게).
  const markets = $derived([...new Set(discoverState.compare.map((k) => k.split(':')[0]))].filter((m): m is DiscoverMarket => m === 'KR' || m === 'US'));
  $effect(() => demandTopics(`p09-${entry.id}`, markets.map((m) => (m === 'KR' ? 'discoverKr' : 'discoverUs'))));

  const rowsByKey = $derived.by(() => {
    const out = new Map<string, ScanRow>();
    for (const env of [desk.discoverKr.env, desk.discoverUs.env]) {
      for (const row of env?.data.rows ?? []) out.set(rowKey(row), row);
    }
    return out;
  });

  const picked = $derived(discoverState.compare.map((key) => ({ key, row: rowsByKey.get(key) ?? null })));

  const gaps = $derived.by(() => {
    const all: Gap[] = [...(desk.discoverKr.env?.data.gaps ?? []), ...(desk.discoverUs.env?.data.gaps ?? [])];
    const want: [string, string][] = [
      // 60일 가격 · 밸류에이션 · 최근 이벤트는 칸마다 §19 ui.symbol_quick.v1 이 채운다(CompareQuickCell) — 서버 공백 줄로 다시 말하지 않는다.
    ];
    return want.flatMap(([field, label]) => {
      const g = all.find((x) => x.field === field);
      return g ? [{ label, reason: g.reason }] : [];
    });
  });

  function supported(row: ScanRow): string[] {
    return (row.match?.outcomes ?? []).filter((o) => o.status === 'SUPPORTED' && o.playbook).map((o) => o.playbook as string);
  }

  function remove(key: string) {
    discoverState.compare = discoverState.compare.filter((k) => k !== key);
    if (discoverState.compare.length === 0) overlays.close(entry.id);
  }
</script>

<Modal {entry} title="비교 — {picked.length}종목">
  {#snippet subtitle()}<span>시장 후보에서 담은 종목 · 값은 스캔·러너 사실 그대로(순위·추천 없음)</span>{/snippet}
  {#if picked.length === 0}
    <p class="blank">비교 바구니가 비어 있다 — 후보 표에서 최대 3종목을 체크한다</p>
  {:else}
    <div class="cols" style:--n={picked.length}>
      {#each picked as p (p.key)}
        <section class="col" aria-label={p.row?.name ?? p.key}>
          {#if p.row}
            {@const r = p.row}
            {@const run = primaryRunner(r.runner)}
            <header class="ch">
              <h3>{r.name ?? r.symbol}</h3>
              <span class="dim mono">{r.symbol} · {r.market}</span>
              <button type="button" class="x" onclick={() => remove(p.key)} aria-label="{r.name ?? r.symbol} 비교에서 빼기">빼기</button>
            </header>
            <dl class="kv">
              <div><dt>등급</dt><dd>{r.grade?.grade ?? '—'}{#if r.grade?.axes_hit.length} · {#each r.grade.axes_hit as a, i (a)}{i > 0 ? ', ' : ''}<Term domain="axis" code={a} />{/each}{/if}</dd></div>
              <div><dt>점수 3축</dt><dd class="tnum">맥락 {scoreText(r.scores.context)} · 스윙 {scoreText(r.scores.swing)} · 장중 {scoreText(r.scores.intraday)}</dd></div>
              <div>
                <dt>전략</dt>
                <dd>
                  <Term domain="strategy" code={r.scan_strategy ?? r.scan_strategies[0] ?? null} empty="—" /> →
                  {#if supported(r).length}{#each supported(r) as s, i (s)}{i > 0 ? ' · ' : ''}<Term domain="strategy" code={s} />{/each}{:else}<Term domain="strategy" code={r.entry_strategy ?? r.playbook} empty="—" />{/if}
                </dd>
              </div>
              <div><dt>핵심 레벨</dt><dd class="tnum">지지 {priceText(r.key_levels?.support ?? null, r.market)} · 저항 {priceText(r.key_levels?.resistance ?? null, r.market)}</dd></div>
              <div>
                <dt>현재가</dt>
                <dd class="tnum">
                  {priceText(r.current_price, r.market)}{r.current_price_stale ? ' · STALE' : ''}{r.current_price_asof ? ` · ${kstStamp(r.current_price_asof, now.minute)}` : ''}
                  {#if r.current_price === null}<span class="dim"> — 스캔 때 {priceText(r.reference_price.value, r.market)}</span>{/if}
                </dd>
              </div>
              <div><dt>시나리오 정합</dt><dd>{#if r.match}<Term domain="matchStatus" code={r.match.status} />{#each r.match.outcomes as o, i (i)} · <Term domain="strategy" code={o.playbook} /> <Term domain="matchStatus" code={o.status} />{#if o.rejection_reason} (<Term domain="rejection" code={o.rejection_reason} />){/if}{/each}{:else}<span class="dim">정합 결과 없음</span>{/if}</dd></div>
              <div><dt>논지</dt><dd>{#if r.thesis}<Term domain="thesisState" code={r.thesis.state} />{r.thesis.days_tracked !== null ? ` · ${r.thesis.days_tracked}일째` : ''}{:else}<span class="dim">—</span>{/if}</dd></div>
              <div>
                <dt>러너</dt>
                <dd>
                  {#if r.runner === null}<span class="dim">모름</span>{:else if run === null}<span class="dim">러너 후보 아님</span>{:else}<Term domain="candidateState" code={run.state} />{#if run.entry_state} · <Term domain="entryState" code={run.entry_state} />{/if}{#if run.wait_label} · {run.wait_label}{/if}{/if}
                </dd>
              </div>
            </dl>
            {#if (r.market === 'KR' || r.market === 'US') && r.symbol}<CompareQuickCell market={r.market} symbol={r.symbol} />{/if}
          {:else}
            <header class="ch">
              <h3 class="mono">{p.key}</h3>
              <button type="button" class="x" onclick={() => remove(p.key)}>빼기</button>
            </header>
            <p class="blank">지금 받은 후보 목록에 이 행이 없다(목록이 바뀌었거나 아직 받는 중)</p>
          {/if}
        </section>
      {/each}
    </div>
    <div class="gaps">
      {#each gaps as g (g.label)}<ContractGap field={g.label} reason={g.reason} compact />{/each}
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

  .gaps {
    display: grid;
    gap: 2px;
    margin-top: 16px;
  }
</style>
