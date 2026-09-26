<script lang="ts">
  /**
   * 시장 후보 · 후보(§5.3 D1–D4, 계약 §17 `ui.discover.v1`). 국장·미장 = 같은 배치·같은 깊이(시장 값만 다르다).
   * 원천 두 개를 섞지 않고 적는다: 스캔 목록·깔때기·면 필터·core = Python 스캔(legacy), 봇 상태·러너 발굴 절 = Rust 러너.
   * "왜 후보인가 / 무엇을 기다리나"는 서버 코드(스캔 전략·후보 유형·등급 근거 축 · 진입 방식·정합 결과·러너 대기 이유)를 사전으로
   * 옮기기만 한다. 생산자가 없는 칸은 서버가 선언한 계약 공백(`gaps`) 줄.
   */
  import type { DiscoverMarket, ScanRow } from '../../data/discover';
  import { demandTopics, desk } from '../../data/client.svelte';
  import type { DiscoverTopicId } from '../../data/protocol';
  import { ago, kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import SkTable from '../../widgets/skeleton/SkTable.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import Term from '../../widgets/Term.svelte';
  import Section from '../auto/Section.svelte';
  import { gapOf, sourceLine } from '../auto/view';
  import RowDefects from '../brief/RowDefects.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import CandidateRadar from './CandidateRadar.svelte';
  import CandidateTable from './CandidateTable.svelte';
  import { discoverState as st } from './state.svelte';
  import { COMPARE_MAX, FACET_KEYS, countText, filterRows, pruneSelection, ratioText, rowKey, scoreText, selectionCount, toggleFacet, type FacetKey } from './view';

  const market = $derived(st.market);
  const topicId = $derived<DiscoverTopicId>(market === 'KR' ? 'discoverKr' : 'discoverUs');
  $effect(() => demandTopics(`discover-${market}`, [topicId]));

  const topic = $derived(market === 'KR' ? desk.discoverKr : desk.discoverUs);
  /** 토글 수 — 어느 시장 응답이든 두 시장 수를 같이 싣는다. */
  const counts = $derived(topic.env?.data.counts ?? desk.discoverKr.env?.data.counts ?? desk.discoverUs.env?.data.counts ?? null);

  const SK_COLUMNS = [
    { label: '순위', width: '48px' },
    { label: '종목' },
    { label: '등급', width: '72px' },
    { label: '점수 3축', width: '96px' },
    { label: '스캔 전략 → 유력 진입' },
    { label: '핵심 레벨', width: '110px' },
    { label: '현재가', width: '96px', align: 'end' as const },
    { label: '봇 상태' },
  ];

  const FACET_LABEL: Record<FacetKey, string> = {
    grade: '등급',
    entry_strategy: '진입 방식',
    candidate_type: '후보 유형',
    axis_hit: '등급 근거 축',
    sector_flag: '섹터 표지',
    origin: '후보 출처',
  };
  const FACET_DOMAIN = {
    grade: null,
    entry_strategy: 'strategy',
    candidate_type: 'strategy',
    axis_hit: 'axis',
    sector_flag: 'sectorFlag',
    origin: 'origin',
  } as const;

  function marketLabel(m: DiscoverMarket): string {
    const c = counts?.[m];
    const word = m === 'KR' ? '국장' : '미장';
    return c?.scan != null ? `${word} ${c.scan}` : word;
  }

  function openRow(row: ScanRow, el: HTMLElement) {
    if (!row.symbol) return;
    overlays.open('drawer', { type: 'symbol', market: row.market, code: row.symbol }, { returnFocus: el });
  }

  function openCompare(event: Event) {
    overlays.open('modal', { type: 'compare' }, { returnFocus: event.currentTarget as HTMLElement });
  }
</script>

<div class="page" data-market={market}>
  <div class="bar">
    <Segmented
      label="시장"
      options={[
        { id: 'KR', label: marketLabel('KR') },
        { id: 'US', label: marketLabel('US') },
      ]}
      value={market}
      onchange={(m) => (st.market = m)}
    />
    {#if counts}
      <span class="runner-count" use:tip={'Rust 러너가 지금 들고 있는 열린 후보 수(스캔 목록과 별개)'}>
        러너 후보 국장 {countText(counts.KR.runner)} · 미장 {countText(counts.US.runner)}
      </span>
    {/if}
    {#if st.compare.length > 0}
      <span class="cmp-bar">
        비교 {st.compare.length}/{COMPARE_MAX}
        <button type="button" class="btn" onclick={openCompare}>비교 열기</button>
        <button type="button" class="link" onclick={() => (st.compare = [])}>비우기</button>
      </span>
    {/if}
  </div>

  <TopicBody state={topic} topic={topicId}>
    {#snippet skeleton()}<div class="sk"><SkLines lines={3} /><SkTable columns={SK_COLUMNS} rows={10} caption="후보 표 불러오는 중" rowHeight="60px" /></div>{/snippet}
    {#snippet children(env)}
      {@const d = env.data}
      {@const selection = pruneSelection(st.filters[market], d.facets)}
      {@const shown = d.rows ? filterRows(d.rows, selection, market) : null}
      {@const src = sourceLine(d.runner.runtime_source)}

      <!-- 요약(맨 위): 스캔 한 줄 -->
      {#if d.scan}
        {@const s = d.scan}
        <p class="scan-line">
          <span><Term domain="scanMode" code={s.scan_mode} /> · 거래일 {s.trading_date ?? '—'}</span>
          {#if s.created_at}<span use:tip={`스캔 파일 ${s.latest_file ?? '—'}`}>스캔 {kstStamp(s.created_at, now.minute)} ({ago(s.created_at, now.minute)})</span>{/if}
          {#if s.freshness}<span class="chip fresh-{s.freshness}"><Term domain="freshness" code={s.freshness} /></span>{/if}
          {#if s.expired}<span class="chip warn">만료된 후보 파일</span>{/if}
          {#if s.run?.scan_run_id}<span class="mono dim" use:tip={s.run.completed_at ? `실행 완료 ${kstStamp(s.run.completed_at, now.minute)}` : null}>실행 {s.run.scan_run_id}</span>{/if}
        </p>
        {#if s.blank_reason}<p class="note">{s.blank_reason}</p>{/if}
        {#if s.grade_note}<p class="note">{s.grade_note}</p>{/if}
      {:else}
        <p class="blank">스캔 후보 — {d.rows_blank_reason ?? '사유 미제공'}</p>
      {/if}

      <div class="grid">
        <!-- D1 발굴 깔때기 -->
        <div class="d1">
          <Section id="{market}-d1" eyebrow="D1" title="발굴 깔때기" meta={d.funnel?.blank_reason ? { tone: 'warn', text: d.funnel.blank_reason } : null}>
            {#if d.funnel}
              {@const f = d.funnel}
              <ol class="funnel">
                {#each f.stages as s, i (s.stage)}
                  <li>
                    {#if i > 0}<span class="arrow" aria-hidden="true">→</span>{/if}
                    <span class="stage-n tnum">{countText(s.count)}</span>
                    <span class="stage-k"><Term domain="funnelStage" code={s.stage} /></span>
                  </li>
                {/each}
              </ol>
              {#if f.rejects_top.length}
                <p class="rejects">
                  탈락 사유 상위
                  {#each f.rejects_top as x, i (i)}
                    <span class="rej">{i > 0 ? ' · ' : ' '}<Term domain="funnelStage" code={x.stage} /> <Term domain="funnelStage" code={x.reason_code} /> <span class="tnum">{countText(x.count)}</span></span>
                  {/each}
                  {#if f.rejects_total_count > f.rejects_top.length}<span class="dim"> (사유 {f.rejects_total_count}종 중)</span>{/if}
                </p>
              {/if}
              {#if f.conversion}
                {@const c = f.conversion}
                <p class="conv">
                  시나리오 전환 {countText(c.converted)}/{countText(c.scenario_attempts)} ({ratioText(c.intake_rate)})
                  {#if c.skipped_top.length}· 건너뜀 {#each c.skipped_top as x, i (x.reason)}{i > 0 ? ' · ' : ''}<Term domain="rejection" code={x.reason} /> {countText(x.count)}{/each}{/if}
                </p>
              {:else if f.conversion_blank_reason}
                <p class="note">{f.conversion_blank_reason}</p>
              {/if}
              <ContractGap field="단계별 탈락 종목 목록" reason="생산자는 단계별 건수만 남긴다 — 단계 클릭 목록 없음" compact />
            {:else}
              <p class="blank">깔때기 — {d.rows_blank_reason ?? '스캔 근거 없음'}</p>
            {/if}
          </Section>
        </div>

        <!-- D2 후보 표 / 레이더 -->
        <div class="d2">
          <Section
            id="{market}-d2"
            eyebrow="D2"
            title="후보"
            meta={shown && d.rows ? { tone: 'muted', text: shown.length === d.rows.length ? `${d.rows.length}행 · 스캔 순서` : `${shown.length}/${d.rows.length}행 · 거른 결과` } : null}
          >
            <div class="view-toggle">
              <Segmented
                label="보기"
                options={[
                  { id: 'table', label: '표' },
                  { id: 'radar', label: '레이더' },
                ]}
                value={st.view}
                onchange={(v) => (st.view = v)}
              />
            </div>
            {#if shown}
              {#if shown.length === 0}
                <p class="blank">{d.rows && d.rows.length > 0 ? '거른 조건에 맞는 후보 없음' : '스캔 후보 0건'}</p>
              {:else if st.view === 'table'}
                <CandidateTable
                  rows={shown}
                  {market}
                  compare={st.compare}
                  runnerKnown={d.runner_join_blank_reason === null}
                  onopen={openRow}
                  oncompare={(row) => st.toggleCompare(rowKey(row))}
                />
              {:else}
                <CandidateRadar rows={shown} {market} onopen={openRow} />
              {/if}
              {#if d.runner_join_blank_reason}<p class="note">봇 상태 모름 — {d.runner_join_blank_reason}</p>{/if}
              <div class="gaps">
                {#each [['current_price_distance', '현재가 기준 레벨까지 거리'], ['sector', '섹터 이름'], ['current_price', '현재가'], ['scenario_match', '시나리오 정합']] as [field, label] (field)}
                  {@const g = gapOf(d.gaps, field)}
                  {#if g}<ContractGap field={label} reason={g.reason} compact />{/if}
                {/each}
              </div>
            {:else}
              <p class="blank">후보 — {d.rows_blank_reason ?? '사유 미제공'}</p>
            {/if}
          </Section>
        </div>

        <!-- D3 면 필터 -->
        <div class="d3">
          <Section id="{market}-d3" eyebrow="D3" title="면 필터" meta={selectionCount(selection) ? { tone: 'muted', text: `${selectionCount(selection)}개 선택` } : null}>
            {#if d.facets}
              {@const facets = d.facets}
              {#each FACET_KEYS as key (key)}
                {#if facets[key].length}
                  <fieldset class="facet">
                    <legend>{FACET_LABEL[key]}</legend>
                    {#each facets[key] as f (f.code ?? '∅')}
                      {@const on = (selection[key] ?? []).includes(f.code)}
                      {@const dom = FACET_DOMAIN[key]}
                      <button type="button" class="chip-btn" aria-pressed={on} onclick={() => (st.filters = { ...st.filters, [market]: toggleFacet(selection, key, f.code) })}>
                        {#if f.code === null}<span class="dim">값 없음</span>{:else if dom}<Term domain={dom} code={f.code} />{:else}{f.code}{/if}
                        <span class="n tnum">{f.count}</span>
                      </button>
                    {/each}
                  </fieldset>
                {/if}
              {/each}
              {#if selectionCount(selection)}
                <button type="button" class="link" onclick={() => (st.filters = { ...st.filters, [market]: {} })}>거르기 풀기</button>
              {/if}
              {@const tags = gapOf(d.gaps, 'tags')}
              {#if tags}<ContractGap field="탐지 태그" reason={tags.reason} compact />{/if}
            {:else}
              <p class="blank">면 필터 — 스캔 후보가 없어 셀 것 없음</p>
            {/if}
          </Section>
        </div>

        <!-- D4 장기 편입 후보(core) -->
        <div class="d4">
          <Section id="{market}-d4" eyebrow="D4" title="장기 편입 후보(core)" meta={d.core.trading_date ? { tone: 'muted', text: `등재일 ${d.core.trading_date}${d.core.ranked_count !== null ? ` · 순위 매긴 ${d.core.ranked_count}` : ''}` } : null}>
            {#if d.core.rows}
              {#if d.core.rows.length === 0}
                <p class="blank">core 스크린 행 0건</p>
              {:else}
                <details class="core" open={market === 'US'}>
                  <summary>상위 {d.core.rows.length}행 — 파일 순서(1층)</summary>
                  <ol class="core-list">
                    {#each d.core.rows as c, i (`${c.symbol}-${i}`)}
                      <li>
                        <span class="tnum dim">{c.position ?? '—'}</span>
                        <button type="button" class="link nm" onclick={(e) => c.symbol && overlays.open('drawer', { type: 'symbol', market, code: c.symbol }, { returnFocus: e.currentTarget })}>{c.name ?? c.symbol ?? '이름 없음'}</button>
                        <span class="dim">{c.sector ?? ''}</span>
                        <span class="tnum">{scoreText(c.composite_score)}</span>
                        {#if c.flags.length}<span class="dim">{#each c.flags as fl, j (fl)}{j > 0 ? ' · ' : ''}<Term domain="coreFlag" code={fl} />{/each}</span>{/if}
                      </li>
                    {/each}
                  </ol>
                </details>
              {/if}
            {:else}
              <p class="blank">{d.core.blank_reason ?? 'core 스크린 산출 없음'}</p>
            {/if}
            {@const g2 = gapOf(d.gaps, 'core_second_layer')}
            {#if g2}<ContractGap field="core 2층 병합" reason={g2.reason} compact />{/if}
          </Section>
        </div>

        <!-- 러너 발굴 — Rust 러너의 열린 후보(스캔 목록과 별개) -->
        <div class="d5">
          <Section id="{market}-runner" eyebrow="러너" title="러너 발굴" meta={{ tone: src.tone, text: src.text, tip: src.tip }}>
            {#if d.runner.rows}
              {@const rr = d.runner.rows}
              {#if d.runner.lanes}
                <p class="lanes">
                  {#each d.runner.lanes as l, i (`${l.state}-${l.entry_state}`)}
                    <span>{i > 0 ? ' · ' : ''}<Term domain="candidateState" code={l.state} />{#if l.entry_state} <Term domain="entryState" code={l.entry_state} />{/if} <span class="tnum">{l.count}</span></span>
                  {/each}
                </p>
              {/if}
              {#if rr.length === 0}
                <p class="blank">러너의 {market === 'KR' ? '국장' : '미장'} 열린 후보 없음</p>
              {:else}
                {#if d.runner.not_in_scan}<p class="note">스캔 목록에 없는 러너 후보 {d.runner.not_in_scan}건 포함</p>{/if}
                <ul class="runner-list">
                  {#each rr as c (c.candidate_id)}
                    <li>
                      <button type="button" class="link nm" onclick={(e) => overlays.open('drawer', { type: 'runtimeCandidate', id: c.candidate_id }, { returnFocus: e.currentTarget })}>{c.name ?? c.symbol ?? c.instrument_id}</button>
                      <span class="dim mono">{c.symbol ?? c.instrument_id}</span>
                      <span><Term domain="candidateState" code={c.state} />{#if c.entry_state} · <Term domain="entryState" code={c.entry_state} />{/if}</span>
                      <span class="dim">{c.strategy_id}@{c.strategy_version} · <Term domain="discoveryAxis" code={c.discovery_axis} />{#if c.scenario} · {c.scenario.wait_label}{/if}{#if c.last_why_not} · <Term domain="noTrade" code={c.last_why_not} />{/if}</span>
                    </li>
                  {/each}
                </ul>
              {/if}
            {:else}
              <p class="blank">러너 발굴 — {d.runner.blank_reason ?? d.runner.runtime_source.blank_reason ?? '사유 미제공'}</p>
            {/if}
          </Section>
        </div>
      </div>

      <RowDefects defects={d.row_defects} cuts={d.cuts} />
    {/snippet}
  </TopicBody>
</div>

<style>
  .page {
    display: grid;
    gap: var(--sp-16);
    min-width: 0;
  }

  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 20px;
  }

  .runner-count {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .cmp-bar {
    display: inline-flex;
    align-items: center;
    gap: 10px;
    margin-left: auto;
    font-size: var(--fs-14);
  }

  .btn {
    font-size: var(--fs-13);
    color: var(--ink);
    background: var(--s2);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    padding: 4px 10px;
    cursor: pointer;
  }

  .link {
    padding: 0;
    font-size: var(--fs-13);
    color: var(--ink2);
    background: none;
    border: 0;
    cursor: pointer;
    text-align: left;
    overflow-wrap: anywhere;
  }

  .link:hover {
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .nm {
    color: var(--ink);
    font-weight: 500;
    font-size: var(--fs-14);
  }

  .sk {
    display: grid;
    gap: 16px;
  }

  .scan-line {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 16px;
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .chip {
    font-size: var(--fs-12);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    padding: 1px 6px;
  }

  .chip.warn,
  .fresh-stale {
    color: var(--warn);
    border-color: var(--warn);
  }

  .note,
  .blank {
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .blank {
    font-size: var(--fs-14);
  }

  .dim {
    color: var(--ink3);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(12, minmax(0, 1fr));
    column-gap: var(--sp-24);
    row-gap: var(--sp-32);
  }

  .d1,
  .d4,
  .d5 {
    grid-column: span 12;
  }

  .d2 {
    grid-column: span 9;
  }

  .d3 {
    grid-column: span 3;
  }

  @media (max-width: 1100px) {
    .grid > div {
      grid-column: 1 / -1;
    }
  }

  .funnel {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 6px 14px;
    padding: 0;
    margin: 0;
    list-style: none;
  }

  .funnel li {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }

  .arrow {
    color: var(--ink3);
  }

  .stage-n {
    font-size: var(--fs-20);
    font-weight: 600;
  }

  .stage-k {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .rejects,
  .conv,
  .lanes {
    margin-top: 8px;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .view-toggle {
    margin-bottom: 10px;
  }

  .gaps {
    display: grid;
    gap: 2px;
    margin-top: 10px;
  }

  .facet {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 0 0 14px;
    padding: 0;
    border: 0;
  }

  .facet legend {
    width: 100%;
    margin-bottom: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .chip-btn {
    display: inline-flex;
    align-items: baseline;
    gap: 6px;
    font-size: var(--fs-13);
    color: var(--ink2);
    background: none;
    border: 1px solid var(--line);
    border-radius: 999px;
    padding: 3px 10px;
    cursor: pointer;
  }

  .chip-btn[aria-pressed='true'] {
    color: var(--ink);
    border-color: var(--accent);
    background: var(--accent-soft);
  }

  .chip-btn .n {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .core summary {
    cursor: pointer;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .core-list,
  .runner-list {
    display: grid;
    gap: 6px;
    padding: 0;
    margin: 8px 0 0;
    list-style: none;
    font-size: var(--fs-13);
  }

  .core-list li {
    display: grid;
    grid-template-columns: 3ch minmax(0, 1.5fr) minmax(0, 1fr) 6ch minmax(0, 1fr);
    gap: 10px;
    align-items: baseline;
  }

  .runner-list li {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 12px;
    padding: 6px 0;
    border-top: 1px solid var(--line);
  }

  @media (max-width: 760px) {
    .core-list li {
      grid-template-columns: 3ch minmax(0, 1fr) 6ch;
    }

    .core-list li > :nth-child(3),
    .core-list li > :nth-child(5) {
      grid-column: 2 / -1;
    }

    .cmp-bar {
      margin-left: 0;
    }
  }
</style>
