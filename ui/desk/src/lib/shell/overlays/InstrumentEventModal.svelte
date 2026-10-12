<script lang="ts">
  /**
   * P-06 이벤트 모달 — 종목 하나의 공시·뉴스(§6 · §19 `ui.instrument_overview.v1` news 구획의 사건 행 = §15 사건 행과 같은 모양).
   * 유형·시각(DART 는 접수일만)·출처 · 분류 칩(해석 아님) · 4단 해석(원문 기반 칸만 — 빈 칸은 생산자 사유 원문) ·
   * 원문 추출 사실(접힘 — 근거 위치·근거 종류) · 의미 출처(원문 AI 요약 모델·생성 시각) · [원문 열기 ↗](https 만).
   * 값이 없거나 최신 응답에서 사라졌으면 그렇다고 적는다(지어내지 않음).
   */
  import { NO_REASON } from '../../blank';
  import type { RuntimeMarket } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { EVENT_TYPE_LABEL } from '../../pages/brief/EventLine.svelte';
  import { STEP_LABELS, factLines, steps } from '../../pages/brief/event';
  import FactList from '../../pages/brief/FactList.svelte';
  import ValueView from '../../pages/brief/ValueView.svelte';
  import { jsonText } from '../../pages/brief/view';
  import { InstrumentQuery } from '../../pages/analysis/query.svelte';
  import { ANALYSIS_KEY_LABELS } from '../../pages/analysis/view';
  import SkKeyValues from '../../widgets/skeleton/SkKeyValues.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Modal from '../Modal.svelte';
  import type { OverlayEntry } from '../overlay.svelte';

  let { entry, market, symbol, id }: { entry: OverlayEntry; market: RuntimeMarket; symbol: string; id: string } = $props();

  const q = new InstrumentQuery<{ kind: 'overview'; market: RuntimeMarket; symbol: string; section: 'news' }>();
  const req = $derived({ kind: 'overview' as const, market, symbol, section: 'news' as const });
  $effect(() => q.set(req));

  const news = $derived(q.state.env?.data.content?.section === 'news' ? q.state.env.data.content.body : null);
  const ev = $derived(news ? ([...news.disclosures.items, ...news.news.items].find((e) => e.id === id) ?? null) : null);
  const title = $derived(ev ? (ev.title ?? ev.id) : '공시·뉴스');
  const findings = $derived(ev?.interpretation && Array.isArray(ev.interpretation.key_changes) ? (ev.interpretation.key_changes as unknown[]) : []);
</script>

<Modal {entry} {title}>
  {#snippet subtitle()}
    <span class="meta">
      {#if ev}
        <span class="chip">{EVENT_TYPE_LABEL[ev.type]}</span>
        <span class="mono">{market} {symbol}</span>
        <span class="tnum">{ev.at ? kstStamp(ev.at, now.ms) : ev.filed_date ? `접수일 ${ev.filed_date}` : (ev.date ?? '시각 없음')}</span>
        {#if ev.source?.name}<span>{ev.source.name}</span>{/if}
      {:else}
        <span class="dim">{market} {symbol} · {id}</span>
      {/if}
    </span>
  {/snippet}

  <div class="ev">
    {#if ev}
      {#if ev.classification && (ev.classification.form_label || ev.classification.risk_level)}
        <p class="chips">
          {#if ev.classification.form_label}<span class="chip">{ev.classification.form_label}</span>{/if}
          {#if ev.classification.risk_level}<span class="chip">{say('risk', ev.classification.risk_level, ev.classification.risk_level)}</span>{/if}
          <span class="dim">분류(해석 아님)</span>
        </p>
      {/if}

      <section aria-labelledby="iev-{entry.id}-steps">
        <h3 id="iev-{entry.id}-steps">해석 — 원문 기반</h3>
        {#if ev.interpretation === null}
          <p class="dim">{ev.blank_reason ?? `해석 없음 — ${NO_REASON}`}</p>
        {:else}
          <ol class="steps">
            {#each steps(ev.interpretation, ev.reaction) as s, i (s.label)}
              <li>
                <span class="n mono" aria-hidden="true">{i + 1}</span>
                <span class="sk">{s.label}</span>
                {#if s.lines.length}
                  <span class="v">{#each s.lines as line, j (j)}<span class="line">{line}</span>{/each}</span>
                {:else}
                  <span class="v dim">없음</span>
                {/if}
              </li>
            {/each}
          </ol>
          {@const why = [
            ev.interpretation.blank_reason,
            ev.interpretation.document_status ? `문서 ${say('document', ev.interpretation.document_status, ev.interpretation.document_status)}` : null,
          ].filter((x): x is string => !!x)}
          {#if why.length}<p class="dim why">{why.join(' · ')}</p>{/if}
          {#if ev.interpretation.meaning}
            {@const m = ev.interpretation.meaning}
            <p class="dim">의미 출처 — 원문 AI 요약 · 모델 {jsonText(m.model ?? null)}{typeof m.generated_at === 'string' ? ` · ${kstStamp(m.generated_at, now.ms)}` : ''}</p>
          {/if}
          <FactList facts={factLines(ev.interpretation.facts)} />
        {/if}
        {#if ev.blank_reason}<p class="dim">{ev.blank_reason}</p>{/if}
      </section>

      {#if findings.length}
        <details class="raw">
          <summary>원문 추출 사실 {findings.length}건 — 근거 위치·종류</summary>
          <div class="raw-body"><ValueView value={findings} labels={ANALYSIS_KEY_LABELS} /></div>
        </details>
      {/if}
    {:else if q.state.env !== null}
      <p class="dim">이 사건이 최신 응답에 없습니다(id {id}).</p>
    {:else if q.state.error}
      <ErrorState error={q.state.error} pending={q.state.pending} onretry={() => q.reload(req)} />
    {:else}
      <SkKeyValues labels={STEP_LABELS} />
      <SkLines lines={4} />
    {/if}
  </div>

  {#snippet footer()}
    <div class="actions">
      {#if ev?.source?.url}
        <a class="act" href={ev.source.url} target="_blank" rel="noopener noreferrer">원문 열기 ↗</a>
      {:else}
        <span class="act off">원문 주소 없음</span>
      {/if}
    </div>
  {/snippet}
</Modal>

<style>
  .meta {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 8px;
  }

  .chip {
    font-size: var(--fs-12);
    color: var(--ink2);
    background: var(--s2);
    border-radius: var(--r-chip);
    padding: 0 6px;
  }

  .dim {
    color: var(--ink3);
    font-size: var(--fs-13);
    overflow-wrap: anywhere;
  }

  .ev {
    display: grid;
    gap: 18px;
  }

  h3 {
    margin-bottom: 6px;
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink3);
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }

  .steps {
    display: grid;
    border-top: 1px solid var(--line);
  }

  .steps li {
    display: grid;
    grid-template-columns: 20px 88px minmax(0, 1fr);
    align-items: start;
    gap: 8px;
    padding: 9px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  .n {
    font-size: var(--fs-12);
    color: var(--ink);
    font-weight: 600;
    line-height: 1.6;
  }

  .sk {
    font-size: var(--fs-13);
    color: var(--ink2);
    line-height: 1.6;
  }

  .v {
    color: var(--ink);
    line-height: 1.6;
    overflow-wrap: anywhere;
  }

  .v .line {
    display: block;
  }

  .why {
    margin-top: 6px;
  }

  .raw {
    border: 1px solid var(--line);
    border-radius: var(--r-panel);
  }

  .raw summary {
    padding: 8px 12px;
    font-size: var(--fs-13);
    color: var(--ink2);
    cursor: pointer;
  }

  .raw-body {
    padding: 0 12px 12px;
    min-width: 0;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .act {
    display: inline-flex;
    align-items: center;
    height: 34px;
    padding: 0 12px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-14);
    color: var(--ink);
  }

  .act.off {
    border-style: dashed;
    color: var(--ink3);
  }
</style>
