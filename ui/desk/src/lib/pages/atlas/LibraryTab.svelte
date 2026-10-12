<script lang="ts">
  /**
   * 자료실 서브탭 — plan/UI.md §5.7(브리핑 "리서치 탭"이 여기로 이동, §7), 원천 = §21 `ui.report_library.v1`.
   * 리포트 목록(종목 리포트 · 전략 자료 · 미분류) · 받은 편지함 대기 수 · 리서치 라운지(로컬 모델 요약 — 원문 발췌는 싣지 않는다).
   * 행 클릭 = P-13. [PDF 업로드]는 쓰기라 비활성 — §22 운영 명령 어휘(제동·해제)에 업로드가 없고 Rust 쓰기 경로도 없다.
   */
  import { NO_REASON, reasonText } from '../../blank';
  import { demandTopics, desk } from '../../data/client.svelte';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import ToggleChip from '../../widgets/ToggleChip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import Term from '../../widgets/Term.svelte';
  import TopicBody from '../brief/TopicBody.svelte';

  $effect(() => demandTopics('atlas-library', ['atlasLibrary']));

  let kind = $state<string | null>(null);

  /** 있는 값만 ' · ' 로 이은 한 줄. */
  const joined = (parts: (string | null | false)[]) => parts.filter((x): x is string => !!x).join(' · ');
</script>

<div class="lib">
  <TopicBody state={desk.atlasLibrary} topic="atlasLibrary">
    {#snippet skeleton()}<SkLines lines={8} />{/snippet}
    {#snippet children(env)}
      {@const d = env.data}
      {@const noBroker = d.items.filter((r) => r.broker === null).length}
      {@const noTarget = d.items.filter((r) => r.target_price_krw === null).length}
      <div class="head">
        <p class="lead">
          자료 <b class="tnum">{d.count.toLocaleString('ko-KR')}</b>건 ·
          {#each Object.entries(d.counts) as [k, n], i (k)}{i ? ' · ' : ''}{say('docKind', k)} {n}{/each}
          · 받은 편지함 대기 <span use:tip={d.inbox.blank_reason ?? `폴더 ${d.inbox.path}`}>{d.inbox.pending ?? reasonText(d.inbox.blank_reason)}</span>
        </p>
        <!-- 증권사·목표가가 없는 자료가 많아(기술신용평가 보고서 등) 행마다 '미상'을 되풀이하지 않고 여기서 한 번 센다. -->
        {#if noBroker || noTarget}<p class="muted">증권사 값 없음 {noBroker}건 · 목표가 없음 {noTarget}건 — 행에는 있는 값만</p>{/if}
        <button type="button" class="upload" aria-disabled="true" use:tip={'업로드 쓰기 경로 없음 — 운영 명령은 제동·해제뿐. 받은 편지함 폴더(data/inbox/reports)에 PDF 를 넣으면 리포트 처리 생산자가 돌 때 처리(대기 수 = 받은 편지함 대기)'}>PDF 업로드</button>
      </div>
      <div class="filters" role="group" aria-label="종류">
        {#each Object.keys(d.counts) as k (k)}
          <ToggleChip label={say('docKind', k)} pressed={kind === k} ontoggle={() => (kind = kind === k ? null : k)} />
        {/each}
      </div>
      {#if d.status !== 'OK'}<Blank reason={d.blank_reason} />{/if}
      <ul class="rows">
        {#each d.items.filter((r) => kind === null || r.doc_kind === kind) as r (r.file_sha256)}
          <li>
            <button type="button" onclick={(e) => overlays.open('drawer', { type: 'atlasItem', source: 'library', id: r.file_sha256 }, { returnFocus: e.currentTarget })}>
              <span class="kind"><Term domain="docKind" code={r.doc_kind} /></span>
              {#if r.symbol}
                <!-- 종목이 맞으면 종목이 머리 — 문서 첫 줄(제목)은 '기업분석 | 2026.10.02' 같은 양식 글자가 많다. -->
                <span class="title">{#if r.name}{r.name} <span class="mono code">{r.symbol}</span>{:else}<span class="mono">{r.symbol}</span>{/if}</span>
              {:else}
                <span class="title">{r.title ?? r.source_file}</span>
              {/if}
              <span class="meta">
                {#if !r.symbol}<Term domain="symbolConfidence" code={r.symbol_confidence} /> · {/if}
                {joined([
                  r.symbol ? r.title : null,
                  r.published_date ? `발간 ${r.published_date}` : null,
                  r.broker,
                  r.target_price_krw !== null ? `목표가 ${r.target_price_krw.toLocaleString('ko-KR')}원` : null,
                  `등록 ${r.registered_at ? kstStamp(r.registered_at, now.ms) : (r.registered_at_blank_reason ?? '시각 없음')}`,
                ])}
              </span>
              {#if r.summary}<span class="thesis">{r.summary.thesis}</span>{/if}
            </button>
          </li>
        {/each}
      </ul>
      {#each d.cuts as c (c.list)}<p class="muted">전체 {c.total_count ?? `(${NO_REASON})`} 중 {c.shown}건 — 응답 상한으로 잘림</p>{/each}
      {#if d.broken.length}
        <section aria-label="읽지 못한 기록">
          <p class="k">읽지 못한 기록 {d.broken.length}건 — 목록에서 뺌(업로드는 남아 있을 수 있음)</p>
          {#each d.broken as b, i (i)}<p class="muted">{b.file ?? '폴더'}: {b.reason}</p>{/each}
        </section>
      {/if}
    {/snippet}
  </TopicBody>
</div>

<style>
  .lib {
    display: grid;
    gap: var(--sp-16);
    min-width: 0;
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px 16px;
  }

  .lead {
    font-size: var(--fs-15);
    color: var(--ink);
  }

  .upload {
    padding: 4px 12px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    color: var(--ink3);
    cursor: not-allowed;
  }

  .filters {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .rows {
    list-style: none;
    padding: 0;
    margin: 0;
    display: grid;
  }

  .rows li {
    border-top: 1px solid var(--line);
  }

  .rows button {
    width: 100%;
    display: grid;
    grid-template-columns: 96px minmax(0, 1fr);
    column-gap: 12px;
    row-gap: 2px;
    text-align: left;
    padding: 8px 4px;
    color: var(--ink);
  }

  .rows button:hover {
    background: var(--s1);
  }

  .kind {
    grid-row: span 3;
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

  .thesis {
    font-size: var(--fs-13);
    color: var(--ink2);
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

  .code {
    margin-left: 4px;
    font-weight: 400;
    color: var(--ink3);
  }

  .mono {
    font-family: var(--f-mono);
    font-size: 0.92em;
  }
</style>
