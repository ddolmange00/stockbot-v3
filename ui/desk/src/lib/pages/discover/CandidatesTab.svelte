<script lang="ts">
  /**
   * 시장 후보 · 후보(§5.3 · 계약 §17 `ui.discover.v1` · §17.1 정보 카드). 2026-09-27 대표님 재구성:
   * - 위: 필터 드롭다운 한 줄 + 스캔·깔때기 한 줄(원시 상태 문구는 점 표지 + 툴팁).
   * - 가운데: 후보 목록(순위 · 종목 · 등급+점수 · 기준가 · 현재가 · 변화율)과, PC(≥1100px)는 오른쪽 고정 칸의 정보 카드
   *   (고른 종목 — 처음엔 첫 행), 좁은 화면은 행을 누르면 전체 화면 시트.
   * - 아래: 러너 발굴(러너의 열린 후보) · 장기 편입 후보(core) — 접힌 한 줄(스캔 목록이 없는 시장은 러너 발굴을 펼친다).
   * 값은 서버 그대로. 없는 값은 사유(표지 툴팁)로.
   */
  import type { DiscoverMarket, ScanRow } from '../../data/discover';
  import { reasonText } from '../../blank';
  import { demandTopics, desk } from '../../data/client.svelte';
  import type { DiscoverTopicId } from '../../data/protocol';
  import { ago, kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Mark from '../../widgets/state/Mark.svelte';
  import Term from '../../widgets/Term.svelte';
  import RowDefects from '../brief/RowDefects.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import CandidateCard from './CandidateCard.svelte';
  import CandidateList from './CandidateList.svelte';
  import FilterBar from './FilterBar.svelte';
  import { discoverState as st } from './state.svelte';
  import { COMPARE_MAX, countText, filterRows, pruneSelection, ratioText, rowKey, scoreText } from './view';

  st.fromUrl();

  const market = $derived(st.market);
  const topicId = $derived<DiscoverTopicId>(market === 'KR' ? 'discoverKr' : 'discoverUs');
  $effect(() => demandTopics(`discover-${market}`, [topicId]));

  const topic = $derived(market === 'KR' ? desk.discoverKr : desk.discoverUs);
  const counts = $derived(topic.env?.data.counts ?? desk.discoverKr.env?.data.counts ?? desk.discoverUs.env?.data.counts ?? null);

  let wide = $state(typeof matchMedia !== 'undefined' && matchMedia('(min-width: 1100px)').matches);
  $effect(() => {
    if (typeof matchMedia === 'undefined') return;
    const mq = matchMedia('(min-width: 1100px)');
    const on = () => (wide = mq.matches);
    mq.addEventListener('change', on);
    return () => mq.removeEventListener('change', on);
  });

  function openCompare(event: Event) {
    overlays.open('modal', { type: 'compare' }, { returnFocus: event.currentTarget as HTMLElement });
  }

  function onSelect(row: ScanRow) {
    if (row.symbol) st.select(row.symbol);
  }

  function onKey(event: KeyboardEvent) {
    if (event.key === 'Escape' && !wide && st.sheetOpen) {
      event.preventDefault();
      st.closeSheet();
    }
  }

  /** 스캔 한 줄의 표지 사유 — 원시 상태 문구(관측일 없음 · 등급 가중 0 · 만료 · 실행 id)를 툴팁으로 모은다. */
  function scanNotes(s: NonNullable<NonNullable<typeof topic.env>['data']['scan']>): string[] {
    const out: string[] = [];
    if (s.expired) out.push(`후보 파일 유효기간 지남${s.expires_at ? ` (${kstStamp(s.expires_at, now.minute)})` : ''}`);
    if (s.freshness && s.freshness !== 'fresh') out.push(`신선도 ${say('freshness', s.freshness)}`);
    if (s.blank_reason) out.push(s.blank_reason);
    if (s.grade_note) out.push(s.grade_note);
    if (s.run?.scan_run_id) out.push(`스캔 실행 ${s.run.scan_run_id}${s.run.completed_at ? ` · 완료 ${kstStamp(s.run.completed_at, now.minute)}` : ''}`);
    if (s.latest_file) out.push(`파일 ${s.latest_file}`);
    return out;
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="page" data-market={market}>
  <TopicBody state={topic} topic={topicId}>
    {#snippet skeleton()}<div class="sk"><SkLines lines={2} /><SkLines lines={8} /></div>{/snippet}
    {#snippet children(env)}
      {@const d = env.data}
      {@const selection = pruneSelection(st.filters[market], d.facets)}
      {@const shown = d.rows ? filterRows(d.rows, selection, market) : null}
      {@const selSymbol = st.selected[market]}
      {@const current = shown ? (shown.find((r) => r.symbol === selSymbol) ?? (wide ? (shown[0] ?? null) : null)) : null}

      <div class="bar">
        <FilterBar
          {market}
          {counts}
          facets={d.facets}
          {selection}
          onmarket={(m: DiscoverMarket) => st.setMarket(m)}
          onchange={(next) => (st.filters = { ...st.filters, [market]: next })}
        />
        {#if st.compare.length > 0}
          <span class="cmp">
            비교 {st.compare.length}/{COMPARE_MAX}
            <button type="button" class="btn" onclick={openCompare}>비교 열기</button>
            <button type="button" class="link" onclick={() => (st.compare = [])}>비우기</button>
          </span>
        {/if}
      </div>

      <!-- 스캔·깔때기 한 줄씩(원시 상태는 점 표지 + 툴팁) -->
      <div class="status">
        {#if d.scan}
          {@const s = d.scan}
          {@const notes = scanNotes(s)}
          <p class="scan">
            <span><Term domain="scanMode" code={s.scan_mode} /> · 거래일 {s.trading_date ?? '—'}</span>
            {#if s.created_at}<span class="dim">{kstStamp(s.created_at, now.minute)} ({ago(s.created_at, now.minute)})</span>{/if}
            {#if notes.length}<Mark reason={notes.join('\n')} tone={s.expired || s.freshness === 'stale' ? 'warn' : 'muted'} label="스캔 상태" />{/if}
            {#if counts}<span class="dim" use:tip={'Rust 러너가 지금 들고 있는 열린 후보 수(스캔 목록과 별개)'}>러너 후보 {countText(counts[market].runner)}</span>{/if}
          </p>
        {:else}
          <p class="scan dim">스캔 후보 — {reasonText(d.rows_blank_reason)}</p>
        {/if}
        {#if d.funnel}
          {@const f = d.funnel}
          {@const rejects = f.rejects_top.map((x) => `${say('funnelStage', x.stage)} · ${say('funnelStage', x.reason_code)} ${countText(x.count)}`)}
          {@const conv = f.conversion ? `시나리오 전환 ${countText(f.conversion.converted)}/${countText(f.conversion.scenario_attempts)} (${ratioText(f.conversion.intake_rate)})` : (f.conversion_blank_reason ?? null)}
          <p class="funnel tnum" use:tip={[rejects.length ? `탈락 사유 상위: ${rejects.join(' / ')}` : null, conv, f.blank_reason].filter(Boolean).join('\n') || null}>
            {#each f.stages as stg, i (stg.stage)}
              {#if i > 0}<span class="arrow" aria-hidden="true">→</span>{/if}
              <span><Term domain="funnelStage" code={stg.stage} /> <b>{countText(stg.count)}</b></span>
            {/each}
          </p>
        {/if}
      </div>

      {#if shown}
        <div class="main" class:wide>
          <div class="list-col">
            {#if shown.length === 0}
              <p class="blank">{d.rows && d.rows.length > 0 ? '거른 조건에 맞는 후보 없음' : '스캔 후보 0건'}</p>
            {:else}
              <p class="meta dim">{shown.length === d.rows?.length ? `${shown.length}종목 · 스캔 순서` : `${shown.length}/${d.rows?.length ?? 0}종목 · 거른 결과`}</p>
              <CandidateList rows={shown} {market} selected={current?.symbol ?? null} onselect={onSelect} />
            {/if}
          </div>
          {#if wide}
            <aside class="card-col" aria-label="정보 카드">
              {#if current}
                {#key `${market}:${current.symbol}`}
                  <CandidateCard row={current} compare={st.compare} oncompare={(row) => st.toggleCompare(rowKey(row))} />
                {/key}
              {:else}
                <p class="blank">왼쪽 목록에서 종목을 고르면 여기에 근거와 시나리오가 뜹니다</p>
              {/if}
            </aside>
          {:else if current && st.sheetOpen}
            <div class="sheet" role="dialog" aria-modal="true" aria-label="{current.name ?? current.symbol} 정보 카드">
              {#key `${market}:${current.symbol}`}
                <CandidateCard row={current} compare={st.compare} oncompare={(row) => st.toggleCompare(rowKey(row))} onclose={() => st.closeSheet()} />
              {/key}
            </div>
          {/if}
        </div>
      {:else if d.scan}
        <!-- 스캔이 없으면 위 스캔 줄이 같은 사유를 이미 말한다(2026-10-11 D1 — 같은 문장 두 줄). -->
        <p class="blank">후보 — {reasonText(d.rows_blank_reason)}</p>
      {/if}

      <!-- 러너 발굴 · 장기 편입 후보 — 접힌 한 줄씩. 스캔 목록이 없는 시장(미장 — 표시 스캔 퇴역, STR-25 S4)은
           러너 발굴이 그 시장의 후보라 펼친 채로 보인다. -->
      <details class="more" open={!shown}>
        <summary>
          러너 발굴 — {#if d.runner.rows}{d.runner.rows.length === 0 ? '열린 후보 없음' : `열린 후보 ${d.runner.rows.length}`}{:else if d.runner.runtime_source.status !== 'READY'}<Mark tone="muted" label="러너 발굴" reason={reasonText(d.runner.blank_reason ?? d.runner.runtime_source.blank_reason, d.runner.runtime_source.status)} text="러너 준비 안 됨" />{:else}{reasonText(d.runner.blank_reason ?? d.runner.runtime_source.blank_reason)}{/if}
        </summary>
        {#if d.runner.rows && d.runner.rows.length}
          {#if d.runner.not_in_scan}<p class="dim small">스캔 목록에 없는 러너 후보 {d.runner.not_in_scan}건 포함</p>{/if}
          <ul class="runner-list">
            {#each d.runner.rows as c (c.candidate_id)}
              <li>
                <button type="button" class="link nm" onclick={(e) => overlays.open('drawer', { type: 'runtimeCandidate', id: c.candidate_id }, { returnFocus: e.currentTarget })}>{c.name ?? c.symbol ?? c.instrument_id}</button>
                <span class="dim mono">{c.symbol ?? c.instrument_id}</span>
                <span><Term domain="candidateState" code={c.state} />{#if c.entry_state} · <Term domain="entryState" code={c.entry_state} />{/if}</span>
                <span class="dim"><Term domain="discoveryAxis" code={c.discovery_axis} />{#if c.scenario} · {c.scenario.wait_label}{/if}{#if c.last_why_not} · <Term domain="noTrade" code={c.last_why_not} />{/if}</span>
              </li>
            {/each}
          </ul>
        {/if}
      </details>
      <!-- 스캔 목록도 러너 후보도 없으면 core 를 펼친 채로 — 첫 화면이 접힌 줄 두 개뿐이지 않게(2026-10-11 감사). -->
      <details class="more" open={!shown && !d.runner.rows?.length}>
        <summary>장기 편입 후보(core) — {d.core.rows ? `${d.core.rows.length}행${d.core.trading_date ? ` · ${d.core.trading_date}` : ''}` : (d.core.blank_reason ?? '산출 없음')}</summary>
        {#if d.core.rows && d.core.rows.length}
          <ol class="core-list">
            {#each d.core.rows as c, i (`${c.symbol}-${i}`)}
              <li>
                <span class="tnum dim">{c.position ?? '—'}</span>
                <button type="button" class="link nm" onclick={(e) => c.symbol && overlays.open('drawer', { type: 'symbol', market, code: c.symbol }, { returnFocus: e.currentTarget })}>{c.name ?? c.symbol ?? '이름 없음'}</button>
                <span class="dim">{c.sector ?? ''}</span>
                <span class="tnum">{scoreText(c.composite_score)}</span>
              </li>
            {/each}
          </ol>
        {/if}
      </details>

      <RowDefects defects={d.row_defects} cuts={d.cuts} />
    {/snippet}
  </TopicBody>
</div>

<style>
  .page {
    display: grid;
    gap: var(--sp-12);
    min-width: 0;
  }

  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: 8px 20px;
  }

  .cmp {
    display: inline-flex;
    align-items: center;
    gap: 10px;
    font-size: var(--fs-13);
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

  .status {
    display: grid;
    gap: 2px;
  }

  .scan,
  .funnel {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 12px;
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .funnel b {
    color: var(--ink);
    font-weight: 600;
  }

  .arrow {
    color: var(--ink3);
  }

  .dim {
    color: var(--ink3);
  }

  .small {
    font-size: var(--fs-12);
  }

  .blank {
    font-size: var(--fs-14);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .meta {
    margin: 0 0 4px;
    font-size: var(--fs-12);
  }

  .main {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--sp-24);
    min-width: 0;
  }

  .main.wide {
    grid-template-columns: minmax(520px, 640px) minmax(0, 1fr);
    align-items: start;
  }

  .list-col {
    min-width: 0;
  }

  .card-col {
    position: sticky;
    top: 8px;
    max-height: calc(100vh - 24px);
    overflow-y: auto;
    overscroll-behavior: contain;
    min-width: 0;
    padding-right: 4px;
  }

  .sheet {
    position: fixed;
    inset: 0;
    z-index: 60;
    overflow-y: auto;
    overscroll-behavior: contain;
    background: var(--bg);
    padding: 16px 16px 32px;
  }

  .more summary {
    cursor: pointer;
    font-size: var(--fs-13);
    color: var(--ink2);
    padding: 8px 0;
    border-top: 1px solid var(--line);
    overflow-wrap: anywhere;
  }

  .runner-list,
  .core-list {
    display: grid;
    gap: 6px;
    padding: 0;
    margin: 4px 0 8px;
    list-style: none;
    font-size: var(--fs-13);
  }

  .runner-list li {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 12px;
  }

  /* 열 폭을 내용에 맞춘다 — 넓은 화면에서 이름과 점수 사이가 1,000px 넘게 벌어지지 않게(2026-10-11 감사). */
  .core-list {
    max-width: 760px;
  }

  .core-list li {
    display: grid;
    grid-template-columns: 3ch minmax(0, 1.5fr) minmax(0, 1fr) 6ch;
    gap: 10px;
    align-items: baseline;
  }
</style>
