<script lang="ts">
  /**
   * 지식 서브탭 — plan/UI.md §5.7, 원천 = §21 `ui.knowledge.v1`(분석 워커가 리포트·전략 자료에서 쌓은 지식 기록).
   * 지식 회로(종류별 건수 · 종목·섹터 수 · 성장 · 최근 항목) + 학습(사후 판정)은 이 모델이 싣지 않아 서버 사유 한 줄.
   * 항목 클릭 = P-13. 지식은 판단 규칙이 아니라 조언 모델의 참고 자료다(화면이 무게를 매기지 않는다).
   */
  import { NO_REASON, reasonText } from '../../blank';
  import { demandTopics, desk } from '../../data/client.svelte';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import Sparkline from '../../widgets/Sparkline.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Term from '../../widgets/Term.svelte';
  import TopicBody from '../brief/TopicBody.svelte';

  $effect(() => demandTopics('atlas-knowledge', ['atlasKnowledge']));
</script>

<div class="kn">
  <TopicBody state={desk.atlasKnowledge} topic="atlasKnowledge">
    {#snippet skeleton()}<SkLines lines={8} />{/snippet}
    {#snippet children(env)}
      {@const d = env.data}
      <p class="lead">
        지식 <b class="tnum">{d.total.toLocaleString('ko-KR')}</b>건 ·
        {#each Object.entries(d.by_kind) as [kind, n], i (kind)}{i ? ' · ' : ''}{say('knowledgeKind', kind)} {n}{/each}
        · 종목 {d.symbol_count} · 섹터 {d.sector_count}{d.first_registered_at ? ` · 축적 시작 ${kstStamp(d.first_registered_at, now.ms)}` : ''}
      </p>
      {#if d.status !== 'OK'}<Blank reason={d.blank_reason} />{/if}
      {#if d.growth.length}
        <section class="growth" aria-label="성장">
          <p class="k">누적 지식 수(등록일 기준)</p>
          <Sparkline points={d.growth.map((g) => [g.date, g.total] as const)} height={40} label="지식 누적 추이" />
          <p class="k">{d.growth[0].date} ~ {d.growth[d.growth.length - 1].date} · {d.growth.length}일에 걸쳐 등록</p>
        </section>
      {/if}
      <ul class="items">
        {#each d.items as item (item.item_id)}
          <li>
            <button type="button" onclick={(e) => overlays.open('drawer', { type: 'atlasItem', source: 'knowledge', id: item.item_id }, { returnFocus: e.currentTarget })}>
              <span class="kind"><Term domain="knowledgeKind" code={item.kind} /></span>
              <span class="title">{item.title}</span>
              <span class="meta">
                {#if item.symbol}{item.name ?? item.symbol} <span class="mono">{item.symbol}</span> · {/if}{#if item.sector}{item.sector} · {/if}등록 {item.registered_at ? kstStamp(item.registered_at, now.ms) : (item.registered_at_blank_reason ?? '시각 없음')}{item.published_date ? ` · 원자료 ${item.published_date}` : ''}{item.source_file ? ` · ${item.source_file}` : ''}
              </span>
            </button>
          </li>
        {/each}
      </ul>
      {#each d.cuts as c (c.list)}<p class="muted">전체 {c.total_count ?? `(${NO_REASON})`} 중 {c.shown}건 — 응답 상한으로 잘림</p>{/each}
      {#if d.broken.length}
        <section aria-label="읽지 못한 기록">
          <p class="k">읽지 못한 기록 {d.broken.length}건 — 목록에서 뺌</p>
          {#each d.broken as b, i (i)}<p class="muted">{b.file ?? '폴더'}: {b.reason}</p>{/each}
        </section>
      {/if}
      <ContractGap field="학습(사후 판정)" reason={reasonText(d.learning_blank_reason)} compact />
    {/snippet}
  </TopicBody>
</div>

<style>
  .kn {
    display: grid;
    gap: var(--sp-16);
    min-width: 0;
  }

  .lead {
    font-size: var(--fs-15);
    color: var(--ink);
  }

  .growth {
    display: grid;
    gap: 4px;
    max-width: 520px;
  }

  .items {
    list-style: none;
    padding: 0;
    margin: 0;
    display: grid;
  }

  .items li {
    border-top: 1px solid var(--line);
  }

  .items button {
    width: 100%;
    display: grid;
    grid-template-columns: 96px minmax(0, 1fr);
    column-gap: 12px;
    row-gap: 2px;
    text-align: left;
    padding: 8px 4px;
    color: var(--ink);
  }

  .items button:hover {
    background: var(--s1);
  }

  .kind {
    grid-row: span 2;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .title {
    font-weight: 600;
    overflow-wrap: anywhere;
  }

  .meta {
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .muted {
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .mono {
    font-family: var(--f-mono);
    font-size: 0.92em;
  }
</style>
