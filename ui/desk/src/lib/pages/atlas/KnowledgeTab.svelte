<script lang="ts">
  /**
   * 지식 서브탭 — plan/UI.md §5.7 · TERDIEN 시안 AtlasKnowledge(10-19), 원천 = §21 `ui.knowledge.v1`(분석 워커가 리포트·전략 자료에서 쌓은 지식 기록).
   * 요약 한 줄 → 성장 줄(누적 추이 + 종류별 건수) → 종류 고르기 + 항목 표(행 = P-13). 학습(사후 판정)·안 읽은 기록은 이 모델이 싣지 않아 계약 공백.
   * 지식은 판단 규칙이 아니라 조언 모델의 참고 자료다(화면이 무게를 매기지 않는다).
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
  let kind = $state<string | null>(null);
  const nf = new Intl.NumberFormat('ko-KR');
</script>

<div class="kn">
  <TopicBody state={desk.atlasKnowledge} topic="atlasKnowledge">
    {#snippet skeleton()}<SkLines lines={8} />{/snippet}
    {#snippet children(env)}
      {@const d = env.data}
      {@const lastAdded = d.growth.at(-1) ?? null}
      {@const week = d.growth.slice(-7).reduce((a, g) => a + g.added, 0)}
      {@const rows = d.items.filter((it) => kind === null || it.kind === kind)}
      <ContractGap field="학습(사후 판정)" reason={reasonText(d.learning_blank_reason)} />
      <ContractGap field="지식 › 안 읽은 기록 · 모두 읽음" reason="ui.knowledge.v1 에 읽음 상태 칸 없음" />
      <ContractGap field="지식 › 종류별 성장 추이" reason="ui.knowledge.v1 growth = 전체 누적만(종류별 일 계열 없음)" />

      <p class="sum">
        <span class="lamp" class:warn={d.status !== 'OK'} aria-hidden="true"></span>
        지식 항목 <b class="m">{nf.format(d.total)}</b>
        {#if d.growth.length}<span class="part">최근 7등록일 <b class="m">+{nf.format(week)}</b></span>{/if}
        <span class="part">종목 <b class="m">{nf.format(d.symbol_count)}</b> · 섹터 <b class="m">{nf.format(d.sector_count)}</b></span>
        {#if lastAdded}<span class="part">마지막 등록일 <b class="m">{lastAdded.date}</b></span>{/if}
      </p>
      {#if d.status !== 'OK'}<Blank reason={d.blank_reason} />{/if}

      <div class="grow" aria-label="성장">
        <div class="gi total">
          <span class="k">누적{d.first_registered_at ? ` · ${kstStamp(d.first_registered_at, now.ms)}부터` : ''}</span>
          <span class="v m">{nf.format(d.total)}</span>
          {#if d.growth.length > 1}<Sparkline points={d.growth.map((g) => [g.date, g.total] as const)} height={26} label="지식 누적 추이" />{/if}
        </div>
        {#each Object.entries(d.by_kind) as [k, n] (k)}
          <div class="gi"><span class="k">{say('knowledgeKind', k)}</span><span class="v m">{nf.format(n)}</span></div>
        {/each}
      </div>

      <section class="sec" aria-label="항목">
        <div class="sh">
          <h2>항목 <span class="mu">최근 등록순</span></h2>
          <div class="seg" role="group" aria-label="종류">
            <button type="button" aria-pressed={kind === null} onclick={() => (kind = null)}>전체</button>
            {#each Object.keys(d.by_kind) as k (k)}<button type="button" aria-pressed={kind === k} onclick={() => (kind = k)}>{say('knowledgeKind', k)}</button>{/each}
          </div>
        </div>
        <div class="tw">
          <table class="t">
            <thead><tr><th>종류</th><th>내용</th><th>종목</th><th>섹터</th><th>출처</th><th>원자료</th><th>등록</th></tr></thead>
            <tbody>
              {#each rows as item (item.item_id)}
                <tr>
                  <td><span class="kd"><Term domain="knowledgeKind" code={item.kind} /></span></td>
                  <td class="ttl"><button type="button" onclick={(e) => overlays.open('drawer', { type: 'atlasItem', source: 'knowledge', id: item.item_id }, { returnFocus: e.currentTarget })}>{item.title}</button></td>
                  <td>{#if item.symbol}{item.name ?? item.symbol} <span class="m mu">{item.symbol}</span>{/if}</td>
                  <td class="i2">{item.sector ?? ''}</td>
                  <td class="m i2 src">{item.source_file ?? item.source}</td>
                  <td class="m">{item.published_date ?? ''}</td>
                  <td class="m">{item.registered_at ? kstStamp(item.registered_at, now.ms) : (item.registered_at_blank_reason ?? '')}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
        {#if rows.length === 0}<p class="mu note">이 종류의 항목 없음</p>{/if}
        {#each d.cuts as c (c.list)}<p class="mu note">전체 {c.total_count ?? `(${NO_REASON})`} 중 {c.shown}건 — 응답 상한</p>{/each}
      </section>

      {#if d.broken.length}
        <section class="sec" aria-label="읽지 못한 기록">
          <div class="sh"><h2>읽지 못한 기록 <span class="mu">{d.broken.length} · 목록에서 뺌</span></h2></div>
          {#each d.broken as b, i (i)}<p class="mu note">{b.file ?? '폴더'}: {b.reason}</p>{/each}
        </section>
      {/if}
    {/snippet}
  </TopicBody>
</div>

<style>
  .kn {
    display: grid;
    min-width: 0;
    font-size: 13px;
  }
  .sum {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 12px;
    margin: 0;
    padding: 11px 0;
    border-bottom: 1px solid var(--line);
    font-size: 15px;
    font-weight: 500;
  }
  .sum .part {
    font-size: 14px;
    font-weight: 400;
    color: var(--ink2);
  }
  .sum b {
    color: var(--ink);
  }
  .lamp {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--ok);
  }
  .lamp.warn {
    background: var(--warn);
  }
  .m {
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
  }
  .mu {
    color: var(--ink3);
  }
  .i2 {
    color: var(--ink2);
  }
  .grow {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 28px;
    padding: 12px 0;
    border-bottom: 1px solid var(--line);
  }
  .gi {
    display: grid;
    gap: 2px;
    align-content: start;
  }
  .gi.total {
    min-width: 160px;
  }
  .gi .k {
    font-size: 12px;
    color: var(--ink3);
  }
  .gi .v {
    font-size: 18px;
    font-weight: 600;
  }
  .sec {
    padding: 14px 0 6px;
    min-width: 0;
  }
  .sh {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 16px;
    margin-bottom: 8px;
  }
  .sh h2 {
    margin: 0;
    font-size: 13px;
    font-weight: 600;
  }
  .sh h2 .mu {
    font-weight: 400;
    font-size: 12px;
  }
  .seg {
    display: inline-flex;
    flex-wrap: wrap;
    padding: 2px;
    border-radius: 7px;
    background: var(--s2);
  }
  .seg button {
    height: 26px;
    padding: 0 10px;
    border: 0;
    border-radius: 5px;
    background: none;
    font: inherit;
    font-size: 12.5px;
    color: var(--ink2);
    cursor: pointer;
    transition: background var(--dur-hover, 120ms) var(--ease, ease);
  }
  .seg button[aria-pressed='true'] {
    background: var(--s1);
    color: var(--ink);
    font-weight: 600;
    box-shadow: 0 1px 2px rgb(0 0 0 / 0.08);
  }
  .tw {
    overflow-x: auto;
  }
  .t {
    width: 100%;
    border-collapse: collapse;
  }
  .t th {
    padding: 4px 8px;
    border-bottom: 1px solid var(--line);
    font-size: 12px;
    font-weight: 500;
    color: var(--ink3);
    text-align: left;
    white-space: nowrap;
  }
  .t td {
    padding: 5px 8px;
    border-bottom: 1px solid var(--line);
    vertical-align: baseline;
    white-space: nowrap;
  }
  .t th:first-child,
  .t td:first-child {
    padding-left: 0;
  }
  .t tbody tr:hover td {
    background: var(--s2);
  }
  .kd {
    font-size: 12px;
    color: var(--ink2);
  }
  .ttl {
    white-space: normal !important;
    min-width: 280px;
  }
  .ttl button {
    padding: 0;
    border: 0;
    background: none;
    font: inherit;
    color: var(--ink);
    text-align: left;
    cursor: pointer;
  }
  .ttl button:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .ttl button:focus-visible,
  .seg button:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }
  .src {
    max-width: 260px;
    white-space: normal !important;
    overflow-wrap: anywhere;
  }
  .note {
    margin: 6px 0 0;
    font-size: 12px;
    overflow-wrap: anywhere;
  }
</style>
