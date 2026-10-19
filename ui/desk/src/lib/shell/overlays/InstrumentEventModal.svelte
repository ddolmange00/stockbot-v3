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
  import ContractGap from '../../widgets/state/ContractGap.svelte';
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
  const TONE_WORD = { GOOD: '호재', BAD: '악재', NEUTRAL: '중립' } as const;
  const findings = $derived(ev?.interpretation && Array.isArray(ev.interpretation.key_changes) ? (ev.interpretation.key_changes as unknown[]) : []);
</script>

<Modal {entry} {title}>
  {#snippet subtitle()}
    <span class="meta">
      {#if ev}
        {#if ev.tone}<span class="tone {ev.tone}" title={ev.tone_terms?.join(' · ') || undefined}>{TONE_WORD[ev.tone]}</span>{/if}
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
        </p>
      {/if}

      {#if ev.tone === undefined && ev.type === 'NEWS'}<ContractGap field="P-06 종목 공시·뉴스 › 호재·악재·중립 표지" reason="이 사건 행에 제목 판정(tone) 없음" />{/if}
      <section aria-labelledby="iev-{entry.id}-steps">
        <h3 id="iev-{entry.id}-steps" class="visually-hidden">4단 판독</h3>
        {#if ev.interpretation === null}
          <p class="dim">{ev.blank_reason ?? `해석 없음 — ${NO_REASON}`}</p>
        {:else}
          <div class="four">
            {#each steps(ev.interpretation, ev.reaction) as s (s.label)}
              <div>
                <b>{s.label}</b>
                {#if s.lines.length}{#each s.lines as line, j (j)}<span class="line">{line}</span>{/each}{:else}<span class="line dim">없음</span>{/if}
              </div>
            {/each}
          </div>
          {@const why = [
            ev.interpretation.blank_reason,
            ev.interpretation.document_status ? `문서 ${say('document', ev.interpretation.document_status, ev.interpretation.document_status)}` : null,
          ].filter((x): x is string => !!x)}
          {#if why.length}<p class="dim why">{why.join(' · ')}</p>{/if}
          {#if ev.interpretation.meaning}
            {@const m = ev.interpretation.meaning}
            <p class="dim">원문 AI 요약 · {jsonText(m.model ?? null)}{typeof m.generated_at === 'string' ? ` · ${kstStamp(m.generated_at, now.ms)}` : ''}</p>
          {/if}
          <FactList facts={factLines(ev.interpretation.facts)} />
        {/if}
        {#if ev.blank_reason}<p class="dim">{ev.blank_reason}</p>{/if}
      </section>

      {#if findings.length}
        <details class="raw">
          <summary>추출 사실 <span class="mono">{findings.length}</span></summary>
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

  /* 4단 판독 = 네 칸 격자(시안 OvEvent) — 칸마다 이름 + 원문 기반 줄. */
  .four {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    border-top: 1px solid var(--line);
  }

  .four > div {
    padding: 8px 12px 8px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
    line-height: 1.55;
    overflow-wrap: anywhere;
  }

  .four b {
    display: block;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
  }

  .four .line {
    display: block;
  }

  .visually-hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
  }

  /* 호재 · 악재 · 중립 표지(BRIEF §1.7 — 서버 판정만, 없으면 그리지 않음). */
  .tone {
    padding: 0 7px;
    border-radius: 999px;
    font-size: var(--fs-12);
    font-weight: 600;
    line-height: 1.6;
  }
  .tone.GOOD {
    color: var(--up);
    background: var(--up-soft);
  }
  .tone.BAD {
    color: var(--down);
    background: var(--down-soft);
  }
  .tone.NEUTRAL {
    color: var(--ink2);
    background: var(--s3);
  }

  .why {
    margin-top: 6px;
  }

  .raw {
    border-top: 1px solid var(--line);
  }

  .raw summary {
    padding: 8px 0;
    font-size: var(--fs-13);
    color: var(--ink2);
    cursor: pointer;
  }

  .raw-body {
    padding: 0 0 12px;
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
