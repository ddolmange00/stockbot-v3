<script lang="ts">
  import { onMount } from 'svelte';
  /**
   * 후보 상세(DESK-1101 §5-4 · 시안 A — PC 오른쪽 패널 · 폰 아래 시트): 세 등급(AI 최종 · 종목 · 셋업 카드)과 각 근거, [AI 해석 · 시나리오 ·
   * 근거] 세 칸, [관심에 담기]. 원천 = `ui.ai_selection_detail.v1`(요청 때 읽음). 문장 · 수치 · 등급은 서버 값 그대로 — 화면은 칸에 놓을 뿐
   * 판정 · 문장을 만들지 않는다. AI 수치 조정은 러너가 아직 쓰지 않는다(서버 `applied_text` 그대로 적는다).
   */
  import type { AiRow, AiSelectionDetail } from '../../data/aiSelection';
  import type { RuntimeMarket } from '../../data/runtime';
  import { requestRuntime } from '../../data/client.svelte';
  import type { FetchError } from '../../data/protocol';
  import { listed } from '../../data/interestList';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { analysisPath } from '../../nav';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import { interestList as il } from '../../shell/interest.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import AiSentences from './AiSentences.svelte';
  import { cardLine, checkLine, eventHead, gateWords, gradeCell, ladderRows, measureName, measureValue, setupText, stockGradeLine } from './candidates';
  import { MARKET_WORD } from './view';

  let {
    market,
    row,
    session,
    trigger = '',
    onleave,
  }: {
    market: RuntimeMarket;
    row: AiRow;
    session: string | null;
    trigger?: string;
    /** 서랍을 열기 전에 — 폰 시트 안이면 시트를 닫는다(서랍이 시트 밑에 깔리지 않게). */
    onleave?: () => void;
  } = $props();

  function openRecord(e: MouseEvent & { currentTarget: HTMLButtonElement }) {
    if (!row.candidate_id) return;
    onleave?.();
    overlays.open('drawer', { type: 'runtimeCandidate', id: row.candidate_id }, { returnFocus: onleave ? null : e.currentTarget });
  }

  let detail = $state.raw<AiSelectionDetail | null>(null);
  let error = $state<FetchError | null>(null);
  let seq = 0;
  let tab = $state<'ai' | 'scenario' | 'basis'>('ai');

  function load() {
    const mine = ++seq;
    const want = row.key;
    void requestRuntime({ kind: 'aiSelectionDetail', market, symbol: row.instrument_id, setup: row.setup, ...(session ? { session } : {}) }).then((outcome) => {
      if (mine !== seq) return;
      if (outcome.kind === 'error') {
        error = outcome.error;
        return;
      }
      error = null;
      if (outcome.env.schema === 'ui.ai_selection_detail.v1' && outcome.env.data.row.key === want) detail = outcome.env.data;
    });
  }

  // 고른 행이 바뀌면 새로, 목록 판이 바뀌면(1분 박자) 같은 행을 다시 읽는다.
  $effect(() => {
    void row.key;
    void trigger;
    load();
  });
  // 다른 행으로 가면 칸은 AI 해석부터.
  let shownKey = '';
  $effect(() => {
    if (row.key !== shownKey) {
      shownKey = row.key;
      tab = 'ai';
      detail = null;
      error = null;
    }
  });

  const d = $derived(detail !== null && detail.row.key === row.key ? detail : null);
  const g = $derived(gradeCell(row));
  const rv = $derived(d?.review ?? null);
  const ladder = $derived(d ? ladderRows(d.scenario, row.current?.price ?? null) : []);

  // [관심에 담기] — 관심 목록(C10, 주문 없음). 목록을 못 읽으면 있는지 모르므로 누를 수 없다.
  onMount(() => {
    void il.load();
  });
  const inList = $derived(row.symbol ? listed(il.data, market, row.symbol) : null);

  function addInterest() {
    if (row.symbol && inList === false) void il.send({ command: 'INTEREST_ADD', market, symbol: row.symbol });
  }

  const SECTION_TITLE = {
    bot_view: '봇이 고른 이유',
    thesis: 'AI 판단',
    catalysts: '재료',
    strengths: '강점',
    bear_case: '반대 논거',
    invalidation: '이 판단이 틀렸다고 볼 조건',
    watch: '최종 후보가 되려면',
  } as const;
  const SECTION_ORDER = ['bot_view', 'thesis', 'catalysts', 'strengths', 'bear_case', 'invalidation', 'watch'] as const;
</script>

<div class="det">
  <div class="head">
    <h4>
      {#if row.symbol}<a href={router.href(analysisPath(market, row.symbol))} class="nm" title={row.name ?? row.symbol}>{row.name ?? row.symbol}</a>{:else}<span class="nm">{row.instrument_id}</span>{/if}
      <small>{row.symbol ?? row.instrument_id} · {MARKET_WORD[market]} · {setupText(row)}</small>
    </h4>
  </div>

  <div class="grades">
    <div>
      <span class="k">AI 최종 등급</span>
      <span class="v g {g.tone}" use:tip={g.tip}><i class="dot" aria-hidden="true"></i>{g.text}</span>
      <span class="w">{#if row.ai}확신 {say('aiConfidence', row.ai.confidence)}{#if rv?.agreement} · {say('aiAgreement', rv.agreement)}{/if}{:else}AI 판정 없음{/if}</span>
    </div>
    <div>
      <span class="k">종목 등급</span>
      <span class="v">{row.stock_grade === 'UNGRADED' ? '등급 없음' : row.stock_grade}</span>
      <span class="w">{d ? stockGradeLine(d.grades.stock) : ''}</span>
    </div>
    <div>
      <span class="k">셋업 카드</span>
      <span class="v">{row.card_grade}</span>
      <span class="w">{d ? cardLine(d.grades.card) : ''}</span>
    </div>
  </div>

  <div class="dtabs" role="tablist" aria-label="{row.name ?? row.instrument_id} 상세">
    {#each [['ai', 'AI 해석'], ['scenario', '시나리오'], ['basis', '근거']] as [id, label] (id)}
      <button type="button" role="tab" aria-selected={tab === id} class:on={tab === id} onclick={() => (tab = id as typeof tab)}>{label}</button>
    {/each}
  </div>

  {#if error && !d}
    <ErrorState {error} onretry={load} compact />
  {:else if !d}
    <SkLines lines={5} />
  {:else if tab === 'ai'}
    {#if rv}
      {#if rv.one_line}<p class="one">{rv.one_line}</p>{/if}
      {#each SECTION_ORDER as key (key)}
        <AiSentences title={SECTION_TITLE[key]} sentences={rv.sections[key]} tone={key === 'bear_case' ? 'bear' : 'plain'} />
      {/each}
      {#if rv.pm?.reason}
        <AiSentences title={rv.demoted_by_pm ? '후보끼리 본 마지막 검토 — 관심으로 내림' : '후보끼리 본 마지막 검토'} sentences={[rv.pm.reason]} />
      {/if}
      {#each rv.event_risk as e, i (i)}
        <div class="ev">
          <span class="evk">{eventHead(e.kind, e.days_to_event)}</span>
          <AiSentences title="" sentences={[e.sentence]} />
        </div>
      {/each}
      {#if rv.agreement_note}
        <AiSentences title="봇 판단과 비교{rv.agreement ? ` — ${say('aiAgreement', rv.agreement)}` : ''}" sentences={[rv.agreement_note]} />
      {/if}
      <p class="stamp">
        AI 분석 {rv.decided_at ? kstStamp(rv.decided_at, now.minute) : '—'} · {setupText(row)} 기준{#if rv.horizon} · 보유 {say('aiHorizon', rv.horizon)}{/if}
        {#if rv.scenario_changed} · 분석 뒤 시나리오가 바뀜{/if}
        {#if rv.inputs_unread > 0} · AI 가 읽지 못한 자료 {rv.inputs_unread}건{/if}
      </p>
    {:else}
      <p class="blank">{d.review_blank_reason ?? row.observe?.text ?? 'AI 판정 없음'}</p>
    {/if}
  {:else if tab === 'scenario'}
    {@const sc = d.scenario}
    {@const moved = sc.after !== null && sc.changed.length > 0}
    <div class="sec">
      <span class="k">시나리오{moved ? ` · AI 조정${sc.valid === false ? ' — 검사 통과 못 함' : ''}` : ''}</span>
      <ol class="ladder" aria-label="시나리오 가격">
        {#each ladder as l (l.key)}
          <li class="lv {l.tone}" class:refused={l.was !== null && sc.valid === false}>
            <span class="lk">{l.label}</span>
            <span class="why">{l.was !== null ? (sc.valid === false ? 'AI 제안 · 적용 안 됨' : 'AI 조정') : ''}</span>
            <span class="lp tnum">{#if l.was}<s class="old">{l.was}</s>{/if}{l.price}</span>
          </li>
        {/each}
      </ol>
      {#if moved && checkLine(sc)}<p class="stamp">조정 뒤 {checkLine(sc)}</p>{/if}
      {#if sc.failures.length}
        <ul class="fails" aria-label="어긴 규칙">
          {#each sc.failures as f, i (i)}<li>{f.text}</li>{/each}
        </ul>
      {/if}
      {#if sc.reason}<AiSentences title="AI 가 고친 까닭" sentences={[sc.reason]} />{/if}
      {#if sc.after_blank_reason}<p class="note">{sc.after_blank_reason}</p>{/if}
      {#if sc.after && sc.applied_text}<p class="note">{sc.applied_text}</p>{/if}
      {#if sc.changed_since_review}<p class="note">검수 뒤 시나리오가 바뀜 — 위 지금 값은 바뀐 시나리오</p>{/if}
      {#if sc.before.expiry_at}<p class="stamp">시나리오 유효 {kstStamp(sc.before.expiry_at, now.minute)}까지</p>{/if}
    </div>
  {:else}
    <div class="sec">
      <span class="k">셋업 카드 {d.grades.card.grade} · {cardLine(d.grades.card)}</span>
      <ul class="ms">
        {#each d.grades.card.measures.slice(0, 8) as m, i (i)}
          <li class:dim={!m.known}><span>{measureName(m)}</span><span class="tnum">{measureValue(m)}</span></li>
        {/each}
      </ul>
      {#if d.grades.card.measures.length > 8}<p class="stamp">그 밖 {d.grades.card.measures.length - 8}개 항목</p>{/if}
    </div>
    <div class="sec">
      <span class="k">종목 등급 {row.stock_grade === 'UNGRADED' ? '없음' : row.stock_grade} · {stockGradeLine(d.grades.stock)}</span>
      {#if d.grades.stock.missing.length}
        <ul class="ms">
          {#each d.grades.stock.missing as m, i (i)}
            <li class="dim"><span>{say('storyItem', m.item)}</span><span>{m.cause ? say('storyCause', m.cause) : '읽지 못함'}</span></li>
          {/each}
        </ul>
      {/if}
    </div>
    <div class="sec">
      <span class="k">러너</span>
      <p class="plain">
        {row.state?.entry ? say('entryState', row.state.entry) : row.state ? say('candidateState', row.state.candidate) : (row.state_blank_reason ?? '—')}
        {#if row.gate} · 관문 미리보기 {gateWords(row.gate)}{/if}
      </p>
      {#if row.candidate_id}
        <button type="button" class="link" onclick={openRecord}>후보 기록 전부 →</button>
      {/if}
    </div>
  {/if}

  {#if row.symbol}
    <div class="acts">
      <button type="button" class="act" disabled={inList !== false || il.busy !== null} onclick={addInterest} use:tip={inList === null ? (il.note ?? '관심 목록을 받는 중') : null}>
        {inList === true ? '관심에 있음' : '관심에 담기'}
      </button>
      {#if il.note && il.data !== null}<span class="note">{il.note}</span>{/if}
    </div>
  {/if}
</div>

<style>
  .det {
    display: grid;
    gap: 16px;
    min-width: 0;
    font-size: var(--fs-15);
  }

  h4 {
    margin: 0;
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
    font-size: var(--fs-18);
    font-weight: 600;
    min-width: 0;
  }

  .nm {
    color: var(--ink);
    text-decoration: none;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 100%;
  }

  a.nm:hover {
    text-decoration: underline;
    text-decoration-color: var(--line2);
    text-underline-offset: 3px;
  }

  h4 small {
    font: 400 var(--fs-13) var(--f-mono);
    color: var(--ink3);
  }

  .grades {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    border-block: 1px solid var(--line);
  }

  .grades > div {
    display: grid;
    gap: 2px;
    align-content: start;
    padding: 8px 12px 8px 0;
    min-width: 0;
  }

  .grades > div + div {
    padding-left: 12px;
    border-left: 1px solid var(--line);
  }

  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .grades .v {
    font-size: var(--fs-16);
    font-weight: 600;
    color: var(--ink);
  }

  .grades .w {
    font-size: var(--fs-12);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .g {
    display: inline-flex;
    align-items: baseline;
    gap: 6px;
  }

  .dot {
    display: inline-block;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    transform: translateY(-1px);
  }

  .g.final {
    color: var(--pt-ink);
  }

  .g.final .dot {
    background: var(--pt);
  }

  .g.watch .dot {
    box-shadow: inset 0 0 0 1.5px var(--ink2);
  }

  .g.reject {
    color: var(--ink3);
  }

  .g.reject .dot {
    background: var(--line2);
  }

  .g.observe {
    color: var(--ink2);
    font-weight: 500;
  }

  .g.observe .dot {
    display: none;
  }

  .dtabs {
    display: flex;
    gap: 16px;
    border-bottom: 1px solid var(--line);
  }

  .dtabs button {
    padding: 0 0 8px;
    font: inherit;
    font-size: var(--fs-14);
    color: var(--ink2);
    background: none;
    border: 0;
    cursor: pointer;
  }

  .dtabs button.on {
    color: var(--ink);
    box-shadow: inset 0 -2px 0 var(--ink);
  }

  .dtabs button:focus-visible,
  .act:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  .one {
    margin: 0;
    font-size: var(--fs-16);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .sec {
    display: grid;
    gap: 8px;
    min-width: 0;
  }

  .ev {
    display: grid;
    gap: 2px;
  }

  .evk {
    font-size: var(--fs-13);
    color: var(--warn);
  }

  .note,
  .stamp,
  .blank {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .stamp {
    font-size: var(--fs-12);
  }

  .blank {
    color: var(--ink2);
  }

  .plain {
    margin: 0;
    font-size: var(--fs-14);
    color: var(--ink);
  }

  .ladder {
    display: grid;
    margin: 0;
    padding: 0 0 0 10px;
    list-style: none;
    border-left: 1px solid var(--line2);
  }

  .lv {
    display: grid;
    grid-template-columns: 72px minmax(0, 1fr) auto;
    align-items: baseline;
    gap: 8px;
    padding: 6px 0;
    border-bottom: 1px dashed var(--line);
    font-size: var(--fs-14);
  }

  .lk {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .why {
    font-size: var(--fs-12);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .lp {
    justify-self: end;
    font-family: var(--f-mono);
  }

  .old {
    margin-right: 6px;
    color: var(--ink3);
  }

  .lv.e .lp {
    color: var(--ink);
    font-weight: 600;
  }

  .lv.tp .lp {
    color: var(--up);
  }

  .lv.sl .lp {
    color: var(--down);
  }

  .lv.now .lk,
  .lv.now .lp {
    color: var(--pt-ink);
  }

  /* 검사를 통과하지 못한 AI 제안 — 새 값은 흐리게(적용 안 됨), 지금 값이 그대로 산다. */
  .lv.refused .lp {
    color: var(--ink3);
    font-weight: 400;
  }

  .lv.refused .old {
    text-decoration: none;
    color: var(--ink);
  }

  .fails {
    display: grid;
    gap: 2px;
    margin: 0;
    padding: 0 0 0 16px;
    font-size: var(--fs-13);
    color: var(--warn);
  }

  .link {
    justify-self: start;
    padding: 0;
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink2);
    background: none;
    border: 0;
    cursor: pointer;
  }

  .link:hover {
    color: var(--ink);
  }

  .link:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  .ms {
    display: grid;
    gap: 4px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .ms li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 12px;
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .ms li > span:first-child {
    overflow-wrap: anywhere;
  }

  .ms li.dim {
    color: var(--ink3);
  }

  .acts {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
    padding-top: 4px;
    border-top: 1px solid var(--line);
  }

  .act {
    min-height: 36px;
    padding: 0 14px;
    font: inherit;
    font-size: var(--fs-14);
    color: var(--ink);
    background: none;
    border: 1px solid var(--line2);
    border-radius: var(--r-panel);
    cursor: pointer;
  }

  .act:disabled {
    color: var(--ink3);
    cursor: default;
  }

  @media (max-width: 760px) {
    .grades .v {
      font-size: var(--fs-15);
    }

    .act {
      min-height: 44px;
    }
  }
</style>
