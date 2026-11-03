<script lang="ts">
  import { onMount } from 'svelte';
  /**
   * 후보 상세(PC 오른쪽 패널 · 폰 아래 시트) — 공용 종목 상세(`StockDetail`, 시안 A+ · 정보 | AI 판단)에 후보 자리의 칸을 넘긴다. 원천 =
   * 장부 행(`row`) + 고른 셋업의 `ui.ai_selection_detail.v1`(요청 때 읽음). 문장 · 수치 · 등급은 서버 값 그대로 — 화면은 칸에 놓을 뿐
   * 판정 · 문장을 만들지 않는다. AI 수치 조정은 러너가 아직 쓰지 않는다(서버 `applied_text` 그대로 — AI 판단 탭의 조정).
   * [정보] = 네 칸(진입 지정가 · 현재가 · 종목 · 카드 · AI 최종) → 가격 축(목표 · 현재가 · 진입 · 분할 · 무효 · 손절) | 후보 사실(진입까지 ·
   * ATR 거리 · 단계 · 셋업 점수 · 손절폭 · 손익비) → 강점 → 근거(셋업 카드 지표 · 종목 등급의 빈 항목 · 러너 상태 · 후보 기록) → 소식.
   * 셋업 카드가 여럿이면 고르는 줄(기본 = 서버가 앞세운 셋업), 카드 행이 없는 러너 후보는 행의 셋업 목록만(상세 요청 없음).
   */
  import type { AiRow, AiSelectionDetail, AiSetup } from '../../data/aiSelection';
  import type { RuntimeMarket } from '../../data/runtime';
  import { requestRuntime } from '../../data/client.svelte';
  import type { FetchError } from '../../data/protocol';
  import { listed } from '../../data/interestList';
  import { say } from '../../glossary';
  import { analysisPath } from '../../nav';
  import { router } from '../../router.svelte';
  import { interestList as il } from '../../shell/interest.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import type { Fact } from '../../widgets/FactList.svelte';
  import NameValues from '../stock/detail/NameValues.svelte';
  import PriceAxis from '../stock/detail/PriceAxis.svelte';
  import StockDetail from '../stock/detail/StockDetail.svelte';
  import type { Bit, Cell } from '../stock/detail/detailModel';
  import type { Part, StockFacts } from '../stock/detail/stockFacts.svelte';
  import { atrDistanceText, cardLine, distanceText, gateWords, gradeCell, measureName, measureValue, ppmPct, priceText, setupText, stockGradeLine } from './candidates';
  import { placeLevels, type AxisLevel } from './holdings';
  import { stopLadder } from './stopLadder';
  import { MARKET_WORD, markCell } from './view';
  import { now } from '../../now.svelte';

  let {
    market,
    row,
    session,
    trigger = '',
    phone = false,
    facts,
    preset = null,
    onleave,
  }: {
    market: RuntimeMarket;
    row: AiRow;
    session: string | null;
    trigger?: string;
    phone?: boolean;
    /** 시험이 받은 답을 넣는다(없으면 부품이 묻는다). */
    facts?: StockFacts;
    /** 시험이 넣는 상세(있으면 요청하지 않는다). */
    preset?: AiSelectionDetail | null;
    /** 서랍을 열기 전에 — 폰 시트 안이면 시트를 닫는다(서랍이 시트 밑에 깔리지 않게). */
    onleave?: () => void;
  } = $props();

  // 셋업 카드 셋업(상세를 물을 수 있는 것) — 여럿이면 고르는 줄, 기본 = 서버가 앞세운 셋업.
  const cardSetups = $derived(row.setups.filter((s) => s.setup !== null));
  let picked = $state<string | null>(null);
  const chosen = $derived<AiSetup | null>(cardSetups.find((s) => s.key === picked) ?? (row.lead?.setup ? row.lead : (cardSetups[0] ?? null)));

  function openRecord(e: MouseEvent & { currentTarget: HTMLButtonElement }) {
    const id = chosen?.candidate_id ?? row.candidate_id;
    if (!id) return;
    onleave?.();
    overlays.open('drawer', { type: 'runtimeCandidate', id }, { returnFocus: onleave ? null : e.currentTarget });
  }

  let detail = $state.raw<AiSelectionDetail | null>(null);
  let error = $state<FetchError | null>(null);
  let seq = 0;

  function load() {
    const mine = ++seq;
    const want = row.key;
    const setup = chosen;
    if (setup === null || setup.setup === null) {
      detail = null;
      return;
    }
    void requestRuntime({ kind: 'aiSelectionDetail', market, symbol: row.instrument_id, setup: setup.setup, ...(session ? { session } : {}) }).then((outcome) => {
      if (mine !== seq) return;
      if (outcome.kind === 'error') {
        error = outcome.error;
        return;
      }
      error = null;
      if (outcome.env.schema === 'ui.ai_selection_detail.v1' && outcome.env.data.row.key === want && outcome.env.data.setup.key === setup.key) detail = outcome.env.data;
    });
  }

  // 고른 행 · 셋업이 바뀌면 새로, 목록 판이 바뀌면(1분 박자) 같은 행을 다시 읽는다.
  $effect(() => {
    void row.key;
    void chosen?.key;
    void trigger;
    if (preset) return;
    load();
  });
  // 다른 행으로 가면 셋업은 서버가 앞세운 것부터.
  let shownKey = '';
  $effect(() => {
    if (row.key !== shownKey) {
      shownKey = row.key;
      picked = null;
      detail = null;
      error = null;
    }
  });

  const got = $derived(preset ?? detail);
  const d = $derived(got !== null && got.row.key === row.key && got.setup.key === chosen?.key ? got : null);
  const g = $derived(gradeCell(chosen ?? row));
  const aiDetail = $derived<Part<AiSelectionDetail>>({ value: d, pending: d === null && error === null && chosen !== null, error: error?.message ?? null });

  // [관심에 담기] — 관심 목록(C10, 주문 없음). 목록을 못 읽으면 있는지 모르므로 누를 수 없다.
  onMount(() => {
    void il.load();
  });
  const inList = $derived(row.symbol ? listed(il.data, market, row.symbol) : null);
  function addInterest() {
    if (row.symbol && inList === false) void il.send({ command: 'INTEREST_ADD', market, symbol: row.symbol });
  }

  // ── 머리 · 오늘 줄 · 네 칸 ──
  const name = $derived(row.name ?? row.symbol ?? row.instrument_id);
  const head = $derived({
    name,
    href: row.symbol ? router.href(analysisPath(market, row.symbol)) : null,
    nameTip: row.name ?? row.symbol,
    code: row.symbol ?? row.instrument_id,
    sub: `${MARKET_WORD[market]} · ${setupText(chosen ?? row)} · ${say('ledgerStage', row.stage)}`,
    big: { text: distanceText(row.entry_distance_bp) ?? '—', hint: row.entry_distance_bp_blank_reason },
    small: { text: '진입까지' },
  });
  const lead = $derived<Bit[]>(
    (chosen ?? row).ai
      ? [{ text: `AI ${g.text}${(chosen ?? row).ai ? ` · 신뢰 ${say('aiConfidence', (chosen ?? row).ai!.confidence)}` : ''}` }]
      : [],
  );
  const mark = $derived(markCell(row.current, now.minute));
  const cells = $derived<Cell[]>([
    { label: '진입 지정가', value: chosen?.entry ? priceText(chosen.entry) : row.entry ? priceText(row.entry) : null, why: chosen?.entry_blank_reason ?? row.entry_blank_reason ?? '—' },
    { label: '현재가', value: row.current?.price ? mark.text : null, sub: row.current?.as_of ? (mark.stale ? '오래됨' : null) : null, why: row.current?.blank_reason ?? '—', hint: mark.tip },
    {
      label: '종목 · 카드',
      value: `${row.stock_grade === null ? '—' : row.stock_grade === 'UNGRADED' ? '등급 없음' : row.stock_grade} · ${chosen?.card_grade ?? row.card_grade ?? '—'}`,
      hint: row.stock_grade_blank_reason,
    },
    { label: 'AI 최종', value: g.text, sub: (chosen ?? row).ai ? `신뢰 ${say('aiConfidence', (chosen ?? row).ai!.confidence)}` : null, hint: g.tip },
  ]);

  // ── 가격 축 | 후보 사실 ──
  const before = $derived(d?.scenario.before ?? null);
  const levels = $derived.by<AxisLevel[]>(() => {
    if (!chosen) return [];
    const raw: Omit<AxisLevel, 'pos'>[] = [];
    const put = (key: string, label: string, price: string | null, tone: AxisLevel['tone'], hint: string | null) => {
      if (price !== null && Number.isFinite(Number(price))) raw.push({ key, label, price, tone, hint });
    };
    const targets = before ? before.targets : chosen.target ? [chosen.target] : [];
    targets.forEach((t, i) => put(`tp${i}`, targets.length > 1 ? `목표 ${i + 1}` : '목표', t, 'tp', '셋업 목표가(시나리오)'));
    put('now', '현재가', row.current?.price ?? null, 'now', mark.tip);
    put('e', '진입', before?.entry ?? chosen.entry, 'e', '셋업 진입가(지정가)');
    (before?.ladder ?? []).forEach((leg, i) => put(`leg${i}`, `분할 ${i + 1}`, leg, 'leg', '시나리오 분할 매수 다리'));
    put('x', '무효선', before?.invalidation ?? chosen.invalidation, 'x', '종가 판정');
    put('h', '손절선', before?.stop ?? chosen.stop, 'h', '장중 즉시');
    return placeLevels(raw);
  });
  const unit = $derived(market === 'KR' ? '원' : ' USD');
  const gapLine = $derived.by(() => {
    if (!chosen) return '';
    const ladder = stopLadder({ entry: before?.entry ?? chosen.entry, x: before?.invalidation ?? chosen.invalidation, h: before?.stop ?? chosen.stop });
    return ladder.gaps
      .filter((x) => x.amount !== null)
      .map((x) => `${x.from === 'E' ? '진입 → 무효' : '무효 → 손절'} −${priceText(x.amount!.replace(/^-/, ''))}${unit}${x.pct ? ` · ${x.pct}` : ''}`)
      .join(' · ');
  });
  const candFacts = $derived.by<Fact[]>(() => {
    if (!chosen) return [];
    const out: Fact[] = [
      row.entry_distance_bp !== null ? { label: '진입까지', value: distanceText(row.entry_distance_bp) } : { label: '진입까지', value: null, why: row.entry_distance_bp_blank_reason ?? '—' },
      row.entry_distance_atr_milli !== null
        ? { label: 'ATR 거리', value: atrDistanceText(row.entry_distance_atr_milli), hint: row.atr ? `일봉 ATR(14) ${priceText(row.atr)}${row.atr_day ? ` · ${row.atr_day} 일봉까지` : ''}` : null }
        : { label: 'ATR 거리', value: null, why: row.entry_distance_atr_milli_blank_reason ?? '—' },
      { label: '단계', value: say('ledgerStage', chosen.stage), hint: chosen.wait.text },
      { label: '셋업 점수', value: ppmPct(chosen.score_ppm), why: '점수 기록 없음' },
    ];
    if (before) {
      out.push(before.risk_pct !== null ? { label: '손절폭', value: `−${Math.abs(before.risk_pct).toFixed(1)}%`, hint: '(진입 − 손절) ÷ 진입' } : { label: '손절폭', value: null, why: before.risk_pct_blank_reason ?? '—' });
      out.push(before.rr1 !== null ? { label: '손익비', value: `1 : ${before.rr1.toFixed(2)}`, hint: '(첫 목표 − 진입) ÷ (진입 − 손절)' } : { label: '손익비', value: null, why: before.rr1_blank_reason ?? '—' });
    }
    return out;
  });
  const strengths = $derived((chosen?.top ?? []).map((t) => t.name).filter((x): x is string => !!x));
  const measures = $derived<Fact[]>(d ? d.grades.card.measures.slice(0, 8).map((m) => ({ label: measureName(m), value: m.known ? measureValue(m) : null, why: measureValue(m) })) : []);
  const missing = $derived<Fact[]>(d ? d.grades.stock.missing.map((m) => ({ label: say('storyItem', m.item), value: null, why: m.cause ? say('storyCause', m.cause) : '읽지 못함' })) : []);
  const runnerLine = $derived(
    chosen
      ? `${chosen.state?.entry ? say('entryState', chosen.state.entry) : chosen.state ? say('candidateState', chosen.state.candidate) : (chosen.state_blank_reason ?? '—')}${chosen.gate ? ` · 관문 미리보기 ${gateWords(chosen.gate)}` : ''}`
      : '',
  );
  // 후보 화면은 행 · 셋업을 이미 가졌다 — AI 판단은 세션 답을 기다리지 않고(이력만 뒤따른다), 상세는 이 화면이 읽은 것.
  const prefer = $derived(chosen ? { session: d?.session ?? session ?? '', setupKey: chosen.key, row, setup: chosen } : null);
</script>

<StockDetail {market} symbol={row.symbol ?? row.instrument_id} place="candidate" {phone} {head} note={row.reason_line} {lead} {cells} mark={row.current?.price ?? null} {session} {aiDetail} {prefer} ondetailretry={load} {facts}>
  {#snippet pre()}
    {#if cardSetups.length > 1}
      <div class="picks" role="tablist" aria-label="셋업">
        {#each cardSetups as s (s.key)}
          <button type="button" role="tab" aria-selected={chosen?.key === s.key} class:on={chosen?.key === s.key} onclick={() => (picked = s.key)}>
            {setupText(s)}<span class="ps">{say('ledgerStage', s.stage)}</span>
          </button>
        {/each}
      </div>
    {/if}
  {/snippet}
  {#snippet top()}
    {#if chosen === null}
      <!-- 셋업 카드가 없는 행 — 러너 후보(카드 행 없음) · 검색식만 걸린 종목: 행이 실은 셋업 · 검색식 목록만(서버 값). -->
      <section class="grp">
        <h4>{row.origin === 'SCAN' ? '검색식 셋업' : '러너 후보'}</h4>
        <ul class="ms">
          {#each row.setups as s (s.key)}
            <li><span>{say('ledgerStage', s.stage)} · {s.wait.text}</span><span class="tnum">{s.entry ? `진입 ${priceText(s.entry)}` : ''}</span></li>
          {/each}
          {#each row.scan as s, i (i)}
            <li><span>{say('setup', s.setup, s.setup ?? '—')}{s.timing ? ` · ${say('setupTiming', s.timing, s.timing)}` : ''}</span><span class="tnum">{s.entry ? `진입 ${priceText(s.entry)}` : ''}</span></li>
          {/each}
        </ul>
        {#if row.candidate_id}<button type="button" class="link" onclick={openRecord}>후보 기록 전부 →</button>{/if}
      </section>
    {:else}
      <section class="grp" aria-label="{name} 가격 축 · 후보">
        <div class="split">
          <PriceAxis {levels} label="{name} 가격 축" minHeight={120} />
          <NameValues facts={candFacts} label="{name} 후보" />
        </div>
        {#if gapLine}<p class="note tnum" use:tip={'진입 → 무효(종가 판정) → 손절(장중 즉시) 사이 간격 — 위쪽 가격 대비'}>{gapLine}</p>{/if}
        {#if before && !before.targets.length}<p class="note">목표 — 시나리오에 목표 없음</p>{/if}
        {#if strengths.length}<p class="note">강점: {strengths.join(' · ')}</p>{/if}
      </section>
      <section class="grp" aria-label="근거">
        {#if error && !d}
          <p class="note">상세를 받지 못함 — {error.message} <button type="button" class="link" onclick={load}>다시</button></p>
        {:else if !d}
          <SkLines lines={4} />
        {:else}
          <h4>셋업 카드 {d.grades.card.grade} · {cardLine(d.grades.card)}</h4>
          <NameValues facts={measures} cols={2} label="셋업 카드 지표" />
          {#if d.grades.card.measures.length > 8}<p class="note">그 밖 {d.grades.card.measures.length - 8}개 항목</p>{/if}
          <h4 class="h2">종목 등급 {row.stock_grade === 'UNGRADED' ? '없음' : row.stock_grade} · {stockGradeLine(d.grades.stock)}</h4>
          <NameValues facts={missing} cols={2} label="종목 등급 빈 항목" />
          <h4 class="h2">러너 · {say('ledgerStage', chosen.stage)}</h4>
          <p class="plain">{runnerLine}</p>
          <p class="note">{chosen.wait.text}</p>
          {#if chosen.candidate_id}<button type="button" class="link" onclick={openRecord}>후보 기록 전부 →</button>{/if}
        {/if}
      </section>
    {/if}
  {/snippet}
  {#snippet acts()}
    {#if row.symbol}
      <!-- [종목분석] — L-5(정민님 11-03): 오른쪽 패널에서 그 종목의 분석 화면으로. -->
      <a class="act go" href={router.href(analysisPath(market, row.symbol))} onclick={() => onleave?.()}>종목분석</a>
      <button type="button" class="act" disabled={inList !== false || il.busy !== null} onclick={addInterest} use:tip={inList === null ? (il.note ?? '관심 목록을 받는 중') : null}>
        {inList === true ? '관심에 있음' : '관심에 담기'}
      </button>
      {#if il.note && il.data !== null}<span class="note">{il.note}</span>{/if}
    {/if}
  {/snippet}
</StockDetail>

<style>
  .grp {
    display: grid;
    gap: 4px;
    min-width: 0;
  }

  h4 {
    margin: 0;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  h4.h2 {
    margin-top: 8px;
  }

  .split {
    display: grid;
    grid-template-columns: minmax(0, 0.9fr) minmax(0, 1.1fr);
    gap: 16px;
    align-items: start;
  }

  .split :global(.nv > div:first-child) {
    border-top: 0;
  }

  .note {
    margin: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .plain {
    margin: 0;
    font-size: var(--fs-14);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .picks {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 14px;
  }

  .picks button {
    padding: 0 0 4px;
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink2);
    background: none;
    border: 0;
    cursor: pointer;
  }

  .picks button.on {
    color: var(--ink);
    box-shadow: inset 0 -2px 0 var(--ink2);
  }

  .picks .ps {
    margin-left: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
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

  .link:focus-visible,
  .act:focus-visible,
  .picks button:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  .act {
    min-height: 36px;
    padding: 0 14px;
    font: inherit;
    font-size: var(--fs-14);
    color: var(--ink);
    background: var(--s2);
    border: 0;
    border-radius: var(--r-ctl);
    cursor: pointer;
  }

  .act.go {
    display: inline-flex;
    align-items: center;
    text-decoration: none;
  }

  .act:disabled {
    color: var(--ink3);
    cursor: default;
  }

  @container stock-detail (max-width: 440px) {
    .split {
      grid-template-columns: minmax(0, 1fr);
    }

    .split :global(.nv > div:first-child) {
      border-top: 1px solid var(--line);
    }
  }
</style>
