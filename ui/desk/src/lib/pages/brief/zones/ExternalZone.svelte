<script lang="ts">
  /**
   * J 외부·야간 컨텍스트 — ui.briefing.v1 `external`(연구 전용 · 판단 가중 0). 네 구획마다 상태 한 줄과 규모(행 수)·면책 원문,
   * 행은 하위 필드가 계약에 없어 원문 키·값으로 펼쳐 본다(형식 미정). 제품 AI 요약은 "AI 보조" 표기.
   */
  import { desk } from '../../../data/client.svelte';
  import type { External, Row, SectionState } from '../../../data/briefing';
  import { now } from '../../../now.svelte';
  import SkKeyValues from '../../../widgets/skeleton/SkKeyValues.svelte';
  import { say } from '../../../glossary';
  import { ZONES, zoneMeta, type ZoneId } from '../board';
  import RowDefects from '../RowDefects.svelte';
  import TopicBody from '../TopicBody.svelte';
  import { scalarText, sourcesLine, stateLine, type ZoneLine } from '../view';
  import Zone from '../Zone.svelte';

  let { folded, ontoggle }: { folded?: boolean; ontoggle?: () => void } = $props();

  const ID: ZoneId = 'J';
  const topic = $derived(desk.briefing);
  const meta = $derived.by((): ZoneLine | string => {
    const x = topic.env?.data.external;
    if (!x) return zoneMeta(ZONES[ID]);
    return sourcesLine(
      [
        ['야간 상품', x.night_products.state],
        ['토큰화 시장', x.tokenized_markets.state],
        ['외부 포지션 합의', x.position_consensus.state],
        ['외부 컨텍스트 신호', x.context_signals.state],
      ],
      now.ms,
    );
  });

  interface Part {
    key: string;
    title: string;
    state: SectionState;
    size: string;
    note: string | null;
    /** null = 구획 없음(사유 = 구획 상태의 blank_reason). */
    rows: Row[] | null;
  }

  /** 목록 길이 — 구획이 없어 null 이면 "—". */
  const n = (rows: Row[] | null) => (rows === null ? '—' : String(rows.length));

  function parts(x: External): Part[] {
    const night = x.night_products;
    return [
      {
        key: 'night',
        title: '토큰화 주식 · GDR',
        state: night.state,
        size: `토큰화 ${n(night.tokenized)} · GDR ${n(night.gdr)}`,
        note: night.source,
        rows: night.tokenized === null && night.gdr === null ? null : [...(night.tokenized ?? []), ...(night.gdr ?? [])],
      },
      {
        key: 'tokenized',
        title: '토큰화 시장',
        state: x.tokenized_markets.state,
        size: `국장 기초 ${x.tokenized_markets.kr_underlying.length} · 현물 연동 ${x.tokenized_markets.backed_spot.length}${
          x.tokenized_markets.counts ? ` · 전체 ${x.tokenized_markets.counts.map(([k, v]) => `${say('source', k, k)} ${v}`).join(' · ')}` : ''
        }`,
        note: x.tokenized_markets.source,
        rows: [...x.tokenized_markets.kr_underlying, ...x.tokenized_markets.backed_spot],
      },
      {
        key: 'consensus',
        title: '외부 포지션 합의',
        state: x.position_consensus.state,
        size: `등록 ${x.position_consensus.registered_count ?? '—'} · 연결 안 됨 ${x.position_consensus.unmapped_count ?? '—'} · 행 ${n(x.position_consensus.rows)}`,
        note: x.position_consensus.disclaimer,
        rows: x.position_consensus.rows,
      },
      {
        key: 'context',
        title: '외부 컨텍스트 신호',
        state: x.context_signals.state,
        size: `${x.context_signals.row_count ?? '—'}행${
          x.context_signals.by_judgment ? ` · ${x.context_signals.by_judgment.map(([k, v]) => `${say('judgment', k, k)} ${v}`).join(' · ')}` : ''
        }`,
        note: x.context_signals.authority ? `권한 ${x.context_signals.authority}` : null,
        rows: x.context_signals.top,
      },
    ];
  }
</script>

<Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle}>
  <div class="body">
    <p class="research">연구 전용 · 판단 가중 0</p>
    <TopicBody state={topic} topic="briefing">
      {#snippet skeleton()}<div class="jbody"><SkKeyValues labels={['토큰화 주식 · GDR', '토큰화 시장', '외부 포지션 합의', '외부 컨텍스트 신호', 'AI 보조']} /></div>{/snippet}
      {#snippet children(env)}
        {@const x = env.data.external}
        <!-- 골격과 값이 같은 칸 높이(다섯 줄) — 펼치기(누름)만 칸을 늘린다. -->
        <div class="jbody">
          <ul class="parts">
            {#each parts(x) as p (p.key)}
              {@const line = stateLine(p.state, now.ms)}
              <li>
                <details>
                  <summary>
                    <span class="t">{p.title}</span>
                    <span class="size tnum">{p.size}</span>
                    <span class="st tone-{line.tone}">{line.text}</span>
                  </summary>
                  {#if p.note}<p class="note">{p.note}</p>{/if}
                  {#if p.rows === null}
                    <p class="note">구획 없음 — {p.state.blank_reason ?? '사유 미제공'}</p>
                  {:else if p.rows.length === 0}
                    <p class="note">행 0{p.state.blank_reason ? ` — ${p.state.blank_reason}` : ''}</p>
                  {:else}
                    <ol class="rows">
                      {#each p.rows as r, i (i)}
                        <li>{Object.entries(r).map(([k, v]) => `${k} ${scalarText(v)}`).join(' · ')}</li>
                      {/each}
                    </ol>
                  {/if}
                </details>
              </li>
            {/each}
          </ul>
          <!-- 제품 AI 요약 줄은 늘 한 줄(골격의 다섯째 줄) — 값이 오거나 비어도 칸 높이가 같다. -->
          {#if x.products_ai.external_products_summary}
            <p class="ai-line"><span class="ai">AI 보조</span><span class="t1">{x.products_ai.external_products_summary}</span></p>
          {:else}
            <p class="ai-line dim"><span class="ai">AI 보조</span><span class="t1">요약 없음 — {x.products_ai.blank_reason ?? '사유 미제공'}</span></p>
          {/if}
          <RowDefects defects={env.data.row_defects} prefixes={['$.data.external']} />
        </div>
      {/snippet}
    </TopicBody>
  </div>
</Zone>

<style>
  .body {
    display: grid;
    gap: 10px;
    min-width: 0;
  }

  .research {
    justify-self: start;
    font-size: var(--fs-12);
    color: var(--ink2);
    border: 1px dashed var(--line2);
    border-radius: var(--r-chip);
    padding: 2px 8px;
  }

  /* 골격(이름·값 5줄)과 값(구획 4줄 + AI 줄)이 같은 최소 높이 — 두 모양 중 큰 쪽(구획 줄 = 26px + 경계 1px). */
  .jbody {
    min-height: calc(var(--kv-row-h) * 5 + 4px);
    min-width: 0;
  }

  .parts {
    display: grid;
  }

  details {
    border-bottom: 1px solid var(--line);
  }

  summary {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 10px;
    min-height: var(--kv-row-h);
    padding: 4px 0;
    cursor: pointer;
    font-size: var(--fs-13);
  }

  .t {
    color: var(--ink);
    font-weight: 500;
  }

  .size {
    color: var(--ink2);
    font-size: var(--fs-12);
  }

  .st {
    margin-left: auto;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  /* 상태 색은 앞 점에만 — 글자는 흐리게(§4.6 2026-09-27 "주의 문구가 사방에 너무 많아"). */
  .tone-warn::before {
    content: '';
    display: inline-block;
    width: 6px;
    height: 6px;
    margin-right: 6px;
    border-radius: 50%;
    vertical-align: 1px;
    background: var(--warn);
  }

  .tone-crit::before {
    content: '';
    display: inline-block;
    width: 6px;
    height: 6px;
    margin-right: 6px;
    border-radius: 50%;
    vertical-align: 1px;
    background: var(--crit);
  }

  .note {
    font-size: var(--fs-12);
    color: var(--ink3);
    padding: 0 0 6px;
  }

  .rows {
    display: grid;
    gap: 2px;
    max-height: 180px;
    overflow: auto;
    padding: 0 0 8px;
    font: 400 var(--fs-12) / 1.5 var(--f-mono);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .ai-line {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-height: var(--kv-row-h);
    min-width: 0;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .t1 {
    min-width: 0;
    line-height: 1.6;
    overflow-wrap: anywhere;
  }

  .ai-line.dim {
    color: var(--ink3);
  }

  .ai {
    flex: none;
    font-size: var(--fs-12);
    color: var(--ink2);
    background: var(--s2);
    border-radius: var(--r-chip);
    padding: 2px 6px;
    height: fit-content;
  }
</style>
