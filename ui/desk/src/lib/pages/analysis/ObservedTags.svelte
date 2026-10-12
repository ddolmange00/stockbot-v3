<script lang="ts">
  /**
   * 관측 태그 · 측정 결과(종합 오른쪽, 계약 c 2026-10-07 — 대표님 "데이터만 띡 보여주면 의미 없다, 좋은 신호인지 나와야") —
   * 서버 `observed_tags` 그대로. 지금 이 종목에 붙은 lake 태그마다, 저장된 tag edge 가 잰 "이 태그가 붙은 후보 vs 안 붙은 후보의
   * 다음 세션 적중률"을 두 막대로 나란히 그린다. 좋은 신호인지는 서버 행의 `significant`(FDR)와 위험차 부호로만 말한다 —
   * 화면은 비율·유의를 다시 계산하지 않는다. 막대 길이 = 적중률 그 자체(0~100%를 이 칸 폭에, 같은 칸 안 비교용).
   * 측정 대상이 아닌 태그·측정 전·표본 없음은 그 사유를 그대로 쓴다. 가중 0 관측(진입·순위·사이징에 쓰지 않음).
   */
  import { NO_REASON } from '../../blank';
  import type { ObservedTag, ObservedTags } from '../../data/observedTags';
  import { say } from '../../glossary';
  import Blank from '../../widgets/state/Blank.svelte';
  import Section from '../auto/Section.svelte';

  let { block }: { block: ObservedTags | null } = $props();

  const SOURCE: Record<string, string> = {
    scrin_fund: '재무 검색 태그',
    scrin_flow: '수급 검색 태그',
    scrin_short: '공매도 검색 태그',
    scan_setup: '검색식 셋업',
    scrin_select: '선정 품질',
  };
  const FDR: Record<string, string> = { base: '기본 묶음', scan_setup: '셋업 묶음', select_quality: '선정 품질 묶음', supply_flow: '수급 묶음', fundamentals: '재무 묶음' };

  const pct = (v: number | null) => (v === null ? '—' : `${(v * 100).toFixed(1)}%`);
  const pp = (v: number | null) => (v === null ? '—' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v * 100).toFixed(1)}%p`);
  const q = (v: number | null) => (v === null ? '—' : v < 0.001 ? '<0.001' : v.toFixed(3));

  /** 서버 상태 + 위험차 부호를 그대로 읽은 한 줄(판정을 새로 만들지 않음). */
  function verdict(t: ObservedTag): { text: string; tone: 'good' | 'bad' | 'flat' | 'none' } {
    const e = t.edge;
    switch (e.status) {
      case 'SIGNIFICANT':
        return (e.edge ?? 0) >= 0 ? { text: '측정상 유의 · 적중률 높음', tone: 'good' } : { text: '측정상 유의 · 적중률 낮음', tone: 'bad' };
      case 'NOT_SIGNIFICANT':
        return { text: '차이가 유의하지 않음', tone: 'flat' };
      case 'NO_SAMPLE':
        return { text: '표본 부족', tone: 'none' };
      case 'NOT_READY':
        return { text: '측정 전', tone: 'none' };
      case 'NOT_MEASURED':
        return { text: '측정 대상 아님', tone: 'none' };
    }
  }

  const ORDER = { SIGNIFICANT: 0, NOT_SIGNIFICANT: 1, NO_SAMPLE: 2, NOT_READY: 3, NOT_MEASURED: 4 } as const;
  const items = $derived(block?.kind === 'facts' ? [...block.items].sort((a, b) => ORDER[a.edge.status] - ORDER[b.edge.status]) : []);
  const unknown = $derived(block?.kind === 'facts' ? block.sources.filter((s) => s.status === 'UNKNOWN') : []);
  const read = $derived(block?.kind === 'facts' ? block.sources.filter((s) => s.status === 'READ') : []);
</script>

<Section id="observed-tags" title="관측 태그 · 측정 결과" observe={block?.kind === 'facts' ? block.authority : null}>
  {#if block === null}
    <Blank reason="현재 서버 판본이 관측 태그를 제공하지 않습니다" compact />
  {:else if block.kind === 'blank'}
    <Blank reason={block.blankReason} compact />
  {:else}
    {@const head = block.tagEdge}
    <p class="lead">
      판정 세션 {block.asOfSession} · 러너와 같은 판독(적재 {block.admissionDelayMinutes}분 뒤부터)
      {#if head.status === 'READY'}
        · 적중 = 다음 세션 고가가 기준 종가보다 {head.hitThresholdPct ?? '—'}% 이상(왕복비용 뺀 뒤) · 측정 {head.asOfDate ?? '—'}
      {:else}
        · 측정 전 — {head.reason ?? NO_REASON}
      {/if}
    </p>

    {#if items.length}
      <ul class="tags">
        {#each items as t (t.code)}
          {@const v = verdict(t)}
          {@const e = t.edge}
          <li>
            <p class="name">
              <span class="code">{say('tag', t.code, t.code)}</span>
              <b class="v {v.tone}">{v.text}</b>
            </p>
            {#if e.treatRate !== null && e.controlRate !== null}
              <div class="bars" role="img" aria-label="{say('tag', t.code, t.code)} 적중률 이 태그 {pct(e.treatRate)} · 없는 후보 {pct(e.controlRate)}">
                <span class="lbl">이 태그</span>
                <span class="track"><i class="treat {v.tone}" style:width="{Math.min(100, e.treatRate * 100)}%"></i></span>
                <span class="num tnum">{pct(e.treatRate)}</span>
                <span class="lbl">없는 후보</span>
                <span class="track"><i class="ctrl" style:width="{Math.min(100, e.controlRate * 100)}%"></i></span>
                <span class="num tnum">{pct(e.controlRate)}</span>
              </div>
              <p class="meta tnum">
                차이 {pp(e.edge)} · 후보 {e.treatN ?? '—'}건 중 적중 {e.treatHits ?? '—'} · q {q(e.qValue)}{e.fdrFamily ? ` (${FDR[e.fdrFamily] ?? e.fdrFamily})` : ''}
              </p>
            {:else}
              <p class="meta">{SOURCE[t.source] ?? t.source} · {e.reason ?? NO_REASON}</p>
            {/if}
          </li>
        {/each}
      </ul>
    {:else}
      <p class="meta">지금 이 종목에 붙은 lake 태그 없음{read.length ? ` — 읽은 출처 ${read.map((s) => SOURCE[s.id] ?? s.id).join(' · ')}` : ''}</p>
    {/if}

    {#if unknown.length}
      <ul class="unknown">
        {#each unknown as s (s.id)}
          <li><span>{SOURCE[s.id] ?? s.id} 읽지 못함</span> — {s.reason ?? NO_REASON}</li>
        {/each}
      </ul>
    {/if}
    <p class="foot">{block.weightNote}{#if block.refreshProblem} · 일부 lake 를 읽지 못함 — {block.refreshProblem}{/if}</p>
  {/if}
</Section>

<style>
  .lead,
  .meta,
  .foot {
    margin: 0;
    font-size: var(--fs-12);
    line-height: 1.55;
    color: var(--ink3);
  }

  .lead {
    margin-bottom: 8px;
  }

  .tags {
    display: grid;
    gap: 12px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .tags li {
    display: grid;
    gap: 4px;
    padding-bottom: 10px;
    border-bottom: 1px solid var(--line);
  }

  .name {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: 2px 12px;
    margin: 0;
  }

  .code {
    font-size: var(--fs-14);
    color: var(--ink);
  }

  .v {
    font-size: var(--fs-12);
    font-weight: 600;
  }

  .v.good {
    color: var(--up);
  }

  .v.bad {
    color: var(--down);
  }

  .v.flat,
  .v.none {
    color: var(--ink3);
    font-weight: 500;
  }

  .bars {
    display: grid;
    grid-template-columns: 56px minmax(0, 1fr) 48px;
    align-items: center;
    gap: 3px 8px;
  }

  .lbl {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .track {
    height: 8px;
    border-radius: 2px;
    background: var(--s2);
    overflow: hidden;
  }

  .track i {
    display: block;
    height: 100%;
    transform-origin: left center;
    animation: grow var(--dur-drawer) var(--ease) both;
  }

  .treat {
    background: var(--ink2);
  }

  .treat.good {
    background: var(--up);
  }

  .treat.bad {
    background: var(--down);
  }

  .ctrl {
    background: var(--ink3);
    opacity: 0.55;
  }

  .num {
    text-align: right;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .unknown {
    display: grid;
    gap: 2px;
    margin: 8px 0 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .unknown span {
    color: var(--ink2);
  }

  .foot {
    margin-top: 8px;
  }

  /* 막대는 처음부터 보이고(길이 = 값), 눈에 띄게 자라나는 것은 transform 만. */
  @keyframes grow {
    from {
      transform: scaleX(0.2);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .track i {
      animation: none;
    }
  }
</style>
