<script lang="ts">
  /**
   * 사건 하나의 상세(P-06 본문 · 이벤트 탭 오른쪽 칸 공용 — 2026-10-11 대표님 승인 D3): 분류 칩(해석 아님) · 4단 해석(원문 기반 칸만,
   * 빈 칸은 생산자 사유 원문) · 영향 종목 칩(→ P-01) · 반응 · 원문 발췌(접힘) · AI 메모(제목 기반 — 4단 밖). 값은 서버 그대로.
   */
  import { NO_REASON } from '../../blank';
  import type { EventRow } from '../../data/briefing';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { axisBasisLine, factLines, steps } from './event';
  import FactList from './FactList.svelte';
  import ValueView from './ValueView.svelte';
  import { jsonText } from './view';

  let { ev, uid }: { ev: EventRow; /** 머리 id 접두(같은 화면에 둘 이상 있을 때 겹치지 않게). */ uid: string | number } = $props();

  function openSymbol(market: string | null, code: string) {
    // 드로어를 열면 모달은 닫힌다(overlay.svelte — 드로어가 그 위 층을 대체).
    if (market) overlays.open('drawer', { type: 'symbol', market, code });
  }
</script>

<div class="detail">
      {#if ev.classification && (ev.classification.category_label || ev.classification.form_label || ev.classification.risk_level)}
        <p class="chips">
          {#each [say('category', ev.classification.category_label, ''), ev.classification.form_label ?? '', say('risk', ev.classification.risk_level, '')] as c, i (i)}
            {#if c}<span class="chip">{c}</span>{/if}
          {/each}
          <span class="dim">분류(해석 아님)</span>
        </p>
      {/if}

      <section aria-labelledby="ev-{uid}-steps">
        <h3 id="ev-{uid}-steps">해석 — 원문 기반</h3>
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
            ev.interpretation.status ? `해석 상태 ${say('status', ev.interpretation.status, ev.interpretation.status)}` : null,
            ev.interpretation.document_status ? `문서 ${say('document', ev.interpretation.document_status, ev.interpretation.document_status)}` : null,
          ].filter((x): x is string => !!x)}
          {#if why.length}
            <p class="dim why">{why.join(' · ')}</p>
          {/if}
          {#if ev.reaction}
            <!-- 반응 축 값 = 발표 직전 완결 5분봉 대비 변화율(%, §15). 축 근거 원문을 함께 — US2Y 는 수익률 방향 대리값(bp 아님). -->
            {@const basis = axisBasisLine(ev.reaction.axis_rows)}
            {#if basis}<p class="dim">반응 축 근거 — {basis}</p>{/if}
          {/if}
          {#if ev.interpretation.meaning}
            {@const m = ev.interpretation.meaning}
            <p class="dim">의미 출처 — {jsonText(m.basis ?? null)} · 모델 {jsonText(m.model ?? null)}{typeof m.generated_at === 'string' ? ` · ${kstStamp(m.generated_at, now.ms)}` : ''}</p>
          {/if}
          <FactList facts={factLines(ev.interpretation.facts)} total={ev.interpretation.facts_total ?? null} />
        {/if}
      </section>

      <section aria-labelledby="ev-{uid}-sym">
        <h3 id="ev-{uid}-sym">영향 종목 · 반응</h3>
        {#if ev.symbols.length}
          <p class="chips">
            {#each ev.symbols as s, i (i)}
              <button type="button" class="sym" disabled={!s.market} onclick={() => openSymbol(s.market, s.code)}>{s.name ?? s.code}</button>
            {/each}
          </p>
        {:else}
          <p class="dim">영향 종목 없음</p>
        {/if}
        <!-- 반응의 확인 코드·반응 축·관측 불가 사유는 방향·리스크 칸에 — 여기는 그 밖의 원문 칸(as_of · intraday_status · kr_next_session 등)을
             구조 렌더러로(원문 JSON 문자열로 찍지 않는다). -->
        {#if ev.reaction === null}
          <p class="rx">반응 관측 없음</p>
        {:else if Object.keys(ev.reaction.rest).length}
          <div class="rest"><ValueView value={ev.reaction.rest} /></div>
        {/if}
      </section>

      {#if ev.provider_text}
        <details class="raw">
          <summary>원문 발췌 · 발행처 요약</summary>
          <p class="raw-body">{ev.provider_text}</p>
        </details>
      {/if}

      {#if ev.ai_note?.text || ev.ai_note?.kr_impact}
        <section aria-labelledby="ev-{uid}-ai">
          <h3 id="ev-{uid}-ai">AI 메모 · 제목 기반</h3>
          {#if ev.ai_note.text}<p class="ai">{ev.ai_note.text}</p>{/if}
          {#if ev.ai_note.kr_impact}<p class="ai">국장 영향 — {ev.ai_note.kr_impact}</p>{/if}
          <p class="dim">{ev.ai_note.model ?? `모델 — ${NO_REASON}`}{ev.ai_note.generated_at ? ` · ${kstStamp(ev.ai_note.generated_at, now.ms)}` : ''}</p>
        </section>
      {/if}
</div>

<style>
  .detail {
    display: grid;
    gap: 14px;
    min-width: 0;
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
  .sym {
    height: 24px;
    padding: 0 8px;
    font-size: var(--fs-13);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    color: var(--ink);
  }
  .sym:hover:not(:disabled) {
    background: var(--s2);
  }
  .rx {
    margin-top: 6px;
    font: 400 var(--fs-12) / 1.5 var(--f-mono);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }
  .rest {
    margin-top: 6px;
    min-width: 0;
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
    font-size: var(--fs-14);
    line-height: 1.6;
    color: var(--ink);
  }
  .ai {
    font-size: var(--fs-14);
    line-height: 1.6;
    color: var(--ink);
  }
</style>
