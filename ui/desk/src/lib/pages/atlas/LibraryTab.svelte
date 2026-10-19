<script lang="ts">
  /**
   * 자료실 서브탭 — plan/UI.md §5.7(브리핑 "리서치 탭"이 여기로 이동, §7) · TERDIEN 시안 AtlasLibrary(10-19), 원천 = §21 `ui.report_library.v1`.
   * 요약 한 줄 → 종류 · 찾기 · [PDF 올리기] → 리포트 표(날짜 · 종류 · 증권사 · 종목 · 제목 · 목표가 · 의견 · 글자 수 · 요약). 행 = P-13.
   * [PDF 올리기]는 쓰기라 비활성 — §22 운영 명령 어휘(제동·해제)에 업로드가 없고 Rust 쓰기 경로도 없다(받은 편지함 폴더에 넣으면 생산자가 처리).
   */
  import { NO_REASON, reasonText } from '../../blank';
  import { demandTopics, desk } from '../../data/client.svelte';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Term from '../../widgets/Term.svelte';
  import TopicBody from '../brief/TopicBody.svelte';

  $effect(() => demandTopics('atlas-library', ['atlasLibrary']));

  let kind = $state<string | null>(null);
  let query = $state('');
  const nf = new Intl.NumberFormat('ko-KR');
</script>

<div class="lib">
  <TopicBody state={desk.atlasLibrary} topic="atlasLibrary">
    {#snippet skeleton()}<SkLines lines={8} />{/snippet}
    {#snippet children(env)}
      {@const d = env.data}
      {@const q = query.trim().toLowerCase()}
      {@const rows = d.items.filter(
        (r) =>
          (kind === null || r.doc_kind === kind) &&
          (!q || [r.title, r.name, r.symbol, r.broker, r.source_file].some((x) => x && x.toLowerCase().includes(q))),
      )}
      <ContractGap field="자료실 › 쪽 수 · 색인 상태" reason="ui.report_library.v1 = 본문 글자 수만(쪽 수·색인 진행 칸 없음)" />
      <ContractGap field="자료실 › 시장(국장·미장) 구분" reason="ui.report_library.v1 리포트 행에 시장 칸 없음" />

      <p class="sum">
        <span class="lamp" class:warn={d.status !== 'OK' || (d.inbox.pending ?? 0) > 0} aria-hidden="true"></span>
        리포트 <b class="m">{nf.format(d.count)}</b>
        <span class="part">{#each Object.entries(d.counts) as [k, n], i (k)}{i ? ' · ' : ''}{say('docKind', k)} <b class="m">{nf.format(n)}</b>{/each}</span>
        <span class="part" use:tip={d.inbox.blank_reason ?? `폴더 ${d.inbox.path}`}>받은 편지함 대기 <b class="m">{d.inbox.pending ?? reasonText(d.inbox.blank_reason)}</b></span>
      </p>
      {#if d.status !== 'OK'}<Blank reason={d.blank_reason} />{/if}

      <div class="ctl">
        <div class="seg" role="group" aria-label="종류">
          <button type="button" aria-pressed={kind === null} onclick={() => (kind = null)}>전체</button>
          {#each Object.keys(d.counts) as k (k)}<button type="button" aria-pressed={kind === k} onclick={() => (kind = k)}>{say('docKind', k)}</button>{/each}
        </div>
        <label class="find">
          <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><circle cx="11" cy="11" r="7"></circle><path d="M20 20l-3.5-3.5"></path></svg>
          <span>찾기</span>
          <input type="search" bind:value={query} placeholder="종목·증권사·제목" />
        </label>
        <button type="button" class="up-btn" aria-disabled="true" use:tip={`업로드 쓰기 경로 없음 — 받은 편지함 폴더(${d.inbox.path})에 PDF 를 넣으면 리포트 처리 생산자가 돌 때 처리`}>
          <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M12 16V4M7 9l5-5 5 5M5 20h14"></path></svg>PDF 올리기
        </button>
      </div>

      <div class="tw">
        <table class="t">
          <thead><tr><th>발간</th><th>종류</th><th>증권사</th><th>종목</th><th>제목</th><th class="r">목표가</th><th>의견</th><th class="r">글자</th><th>등록</th></tr></thead>
          <tbody>
            {#each rows as r (r.file_sha256)}
              <tr>
                <td class="m" use:tip={r.published_date_blank_reason}>{r.published_date ?? ''}</td>
                <td><Term domain="docKind" code={r.doc_kind} /></td>
                <td class="i2" use:tip={r.broker_blank_reason}>{r.broker ?? ''}</td>
                <td>{#if r.symbol}{r.name ?? r.symbol} <span class="m mu">{r.symbol}</span>{:else}<span class="mu"><Term domain="symbolConfidence" code={r.symbol_confidence} /></span>{/if}</td>
                <td class="ttl">
                  <button type="button" onclick={(e) => overlays.open('drawer', { type: 'atlasItem', source: 'library', id: r.file_sha256 }, { returnFocus: e.currentTarget })}>{r.title ?? r.source_file}</button>
                  {#if r.summary}<span class="thesis">{r.summary.thesis}</span>{/if}
                </td>
                <td class="r m" use:tip={r.target_price_blank_reason}>{r.target_price_krw !== null ? `${nf.format(r.target_price_krw)}원` : ''}</td>
                <td use:tip={r.opinion_blank_reason}>{#if r.opinion}<span class="op">{r.opinion}</span>{/if}</td>
                <td class="r m" use:tip={r.text_blank_reason}>{r.full_text_chars !== null ? nf.format(r.full_text_chars) : ''}</td>
                <td class="m mu">{r.registered_at ? kstStamp(r.registered_at, now.ms) : (r.registered_at_blank_reason ?? '')}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      {#if rows.length === 0}<p class="mu note">맞는 리포트 없음</p>{/if}
      {#each d.cuts as c (c.list)}<p class="mu note">전체 {c.total_count ?? `(${NO_REASON})`} 중 {c.shown}건 — 응답 상한</p>{/each}
      {#if d.broken.length}
        <section aria-label="읽지 못한 기록" class="broken">
          <p class="note">읽지 못한 기록 {d.broken.length}건 — 목록에서 뺌</p>
          {#each d.broken as b, i (i)}<p class="mu note">{b.file ?? '폴더'}: {b.reason}</p>{/each}
        </section>
      {/if}
    {/snippet}
  </TopicBody>
</div>

<style>
  .lib {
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
  .ctl {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px 16px;
    padding: 12px 0 10px;
  }
  .seg {
    display: inline-flex;
    flex-wrap: wrap;
    padding: 2px;
    border-radius: 7px;
    background: var(--s2);
  }
  .seg button {
    height: 28px;
    padding: 0 11px;
    border: 0;
    border-radius: 5px;
    background: none;
    font: inherit;
    font-size: 13px;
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
  .find {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 30px;
    padding: 0 10px;
    border: 1px solid var(--line2);
    border-radius: 6px;
    color: var(--ink3);
    font-size: 12px;
  }
  .find input {
    width: 180px;
    border: 0;
    background: none;
    font: inherit;
    font-size: 13px;
    color: var(--ink);
    outline: none;
  }
  .find:focus-within {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }
  .up-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 30px;
    margin-left: auto;
    padding: 0 12px;
    border: 1px solid var(--line2);
    border-radius: 6px;
    background: none;
    font: inherit;
    color: var(--ink3);
    cursor: not-allowed;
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
  .t .r {
    text-align: right;
  }
  .t tbody tr:hover td {
    background: var(--s2);
  }
  .ttl {
    white-space: normal !important;
    min-width: 300px;
  }
  .ttl button {
    padding: 0;
    border: 0;
    background: none;
    font: inherit;
    color: var(--ink);
    text-align: left;
    cursor: pointer;
    overflow-wrap: anywhere;
  }
  .ttl button:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .ttl button:focus-visible,
  .seg button:focus-visible,
  .up-btn:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }
  .thesis {
    display: block;
    font-size: 12px;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }
  .op {
    padding: 1px 6px;
    border-radius: 999px;
    background: var(--s3);
    font-size: 12px;
  }
  .note {
    margin: 6px 0 0;
    font-size: 12px;
    overflow-wrap: anywhere;
  }
  .broken {
    padding-top: 10px;
  }
  @media (max-width: 760px) {
    .up-btn {
      margin-left: 0;
    }
  }
</style>
