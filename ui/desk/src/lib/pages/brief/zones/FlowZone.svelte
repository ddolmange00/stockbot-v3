<script lang="ts">
  /**
   * D 수급 — ui.sector_flow.v1 `flows.boards`(KOSPI·KOSDAQ): 외국인·기관 순매수 20일 z(단위 없음 — 그대로), 외국인 5·20일 누적.
   * 표는 3행 × 5열(머리 + 보드 행 KOSPI · KOSDAQ, 열 = 보드 · 외국인 강도 · 기관 강도 · 외국인 누적 5일 · 20일).
   * 누적 값은 보드의 서버 `unit` · `unit_verified` 로만 표기한다(§15 flows, view.ts flowCum): 검증된 KRW = 억 · 검증된 SHARES = 주 ·
   * 검증 전 = "주"·"억" 없이 숫자 + 표 아래 "단위 미확인"(사유 `unit_verified_reason` 은 툴팁 — 키보드 포커스로도) ·
   * unit null = 숫자 + "단위 미상"과 사유 원문.
   * 미장은 투자자 수급 원천이 없어(`us_flows: null`) 흐린 한 줄 — 사유는 서버 `us_flows_blank_reason`(받기 전에는 §8 패리티 문구).
   * §23: 국장 = 생산자 investor_flow 의 시장 합계 최근 정산 세션 한 줄(`investor_market`, 단위 미검증이면 "단위 미확인") ·
   * 미장 = FINRA 장외 공매도 거래량 비중 한 줄(`us_short_volume` — "수급 아님" 별도 축, 한계 문장은 툴팁).
   * 행 클릭 → 이벤트 탭 수급 필터는 계약 공백이라 행을 누를 수 없다(plan/UI.md §13·§15 잔여).
   */
  import { errorText, reasonText } from '../../../blank';
  import { desk } from '../../../data/client.svelte';
  import { currentError, describeError } from '../../../data/protocol';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import SkTable from '../../../widgets/skeleton/SkTable.svelte';
  import Blank from '../../../widgets/state/Blank.svelte';
  import { ZONES, zoneMeta, type ZoneId } from '../board';
  import RowDefects from '../RowDefects.svelte';
  import TopicBody from '../TopicBody.svelte';
  import type { FlowBoard } from '../../../data/briefing';
  import { flowCum, stateLine, type CumState, type ZoneLine } from '../view';
  import Zone from '../Zone.svelte';

  let {
    market,
    folded,
    ontoggle,
    embedded = false,
  }: {
    market: BriefMarket;
    folded?: boolean;
    ontoggle?: () => void;
    /** 시장판 안에 넣을 때(2026-09-24 대표님 "수급은 국장,미장 시장 안에 같이") — 구획 머리 없이 작은 머리 줄만. */
    embedded?: boolean;
  } = $props();

  const ID: ZoneId = 'D';
  const topic = $derived(desk.sectorFlow);
  const flows = $derived(topic.env?.data.flows ?? null);
  /** 미장 수급 사유 = 서버 `us_flows_blank_reason`(§15 — us_flows null), 받기 전에는 조회 오류 또는 응답 대기. */
  const usReason = $derived.by(() => {
    if (topic.env) return reasonText(topic.env.data.us_flows_blank_reason);
    const err = currentError(topic);
    return err ? errorText('수급 조회', describeError(err)) : '응답 대기';
  });
  const meta = $derived.by((): ZoneLine | string => {
    if (!topic.env || !flows) return zoneMeta(ZONES[ID]);
    if (market !== 'US') return stateLine(flows.state, now.ms);
    return { tone: 'muted', text: `미장 미지원 — ${usReason}`, tip: usReason };
  });

  /** 생산자 순매수 수량(단위 검증 전이라 접미사 없음). */
  const signedQty = (v: number | null) => (v === null ? '—' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toLocaleString('ko-KR')}`);
  const z = (v: number | null) => (v === null ? '—' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(2)}`);
  const dir = (v: number | null) => (v === null || v === 0 ? '' : v > 0 ? 'up' : 'down');
  /** 보드의 누적 표기 상태(두 칸이 같은 단위라 값과 무관 — 0 으로 판정). */
  const cumState = (b: FlowBoard): CumState => flowCum(0, b.unit, b.unit_verified).state;
  const cum = (v: number | null, b: FlowBoard) => (v === null ? null : flowCum(v, b.unit, b.unit_verified));

  interface Metric {
    label: string;
    value: (b: FlowBoard) => number | null;
    text: (b: FlowBoard) => string;
  }

  /** 열 = 지표(3행 × 5열 — 머리 + KOSPI · KOSDAQ 행, 2026-09-24 대표님 "수급은 지금 3행 5열로"). */
  const METRICS: readonly Metric[] = [
    { label: '외국인 강도(20일 z)', value: (b) => b.foreign_net_z20, text: (b) => z(b.foreign_net_z20) },
    { label: '기관 강도(20일 z)', value: (b) => b.inst_net_z20, text: (b) => z(b.inst_net_z20) },
    { label: '외국인 누적 5일', value: (b) => b.foreign_cum5_krw, text: (b) => cum(b.foreign_cum5_krw, b)?.text ?? '—' },
    { label: '외국인 누적 20일', value: (b) => b.foreign_cum20_krw, text: (b) => cum(b.foreign_cum20_krw, b)?.text ?? '—' },
  ];
  /** 단위 원문 한 줄 — "SHARES(PRODUCER_DOC …)". */
  const unitText = (b: FlowBoard) => `${b.unit ?? '단위 없음'}${b.unit_basis ? `(${b.unit_basis})` : ''}`;
  /** 보드 머리 툴팁 — 세션·상태·원천 + 누적 원숫자 · 단위와 근거 · 검증 사유 원문. */
  function rowTip(b: FlowBoard): string {
    return [
      `${b.board} · 수급 세션 ${b.flow_asof_session ?? '—'} · ${b.state ?? reasonText(b.blank_reason)}${b.source ? ` · ${b.source}` : ''}`,
      `외국인 5일 ${cum(b.foreign_cum5_krw, b)?.exact ?? '—'} · 20일 ${cum(b.foreign_cum20_krw, b)?.exact ?? '—'}`,
      unitText(b),
      ...(b.unit_verified === true ? [] : [b.unit_verified_reason ?? '단위 검증 사유 없음']),
      ...(b.blank_reason && b.blank_reason !== b.unit_verified_reason ? [b.blank_reason] : []),
    ].join(' · ');
  }

  interface UnitNote {
    state: Exclude<CumState, 'ok'>;
    boards: string;
    /** 서버 사유 원문(보드마다 다르면 이어서). */
    reason: string;
  }

  /**
   * 표 아래 단위 알림 — 검증 전(unverified) = "단위 미확인" + 사유는 툴팁(키보드 포커스로도) · 단위 없음(unknown) = "단위 미상" +
   * 사유 원문(서버 `unit_verified_reason` · 보드 행 `blank_reason`). 검증된 보드는 알림 없음.
   */
  function unitNotes(boards: readonly FlowBoard[]): UnitNote[] {
    const notes: UnitNote[] = [];
    for (const state of ['unverified', 'unknown'] as const) {
      const hit = boards.filter((b) => cumState(b) === state);
      if (!hit.length) continue;
      const why = hit.map((b) =>
        state === 'unverified'
          ? `${unitText(b)} — ${b.unit_verified_reason ?? '단위 검증 사유 없음'}`
          : b.unit !== null
            ? `표기 규칙 없는 단위 ${b.unit}`
            : (b.unit_verified_reason ?? b.blank_reason ?? '서버 사유 없음'),
      );
      notes.push({ state, boards: hit.map((b) => b.board).join(' · '), reason: [...new Set(why)].join(' · ') });
    }
    return notes;
  }
</script>

{#if embedded}
  <div class="emb">
    <p class="eh">
      <span class="en">수급</span>
      {#if typeof meta === 'string'}<span class="em">{meta}</span>{:else}<span class="em tone-{meta.tone}" use:tip={meta.tip}>{meta.text}</span>{/if}
    </p>
    {@render body()}
  </div>
{:else}
  <Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle}>
    {@render body()}
  </Zone>
{/if}

{#snippet body()}
  <div class="stack">
    {#if market !== 'US'}
      <TopicBody state={topic} topic="sectorFlow">
        {#snippet skeleton()}<SkTable caption="수급 — 외국인·기관(KOSPI·KOSDAQ)" columns={[{ label: '보드' }, ...METRICS.map((m) => ({ label: m.label, align: 'end' as const }))]} rows={2} />{/snippet}
        {#snippet children(env)}
          {@const f = env.data.flows}
          <!-- 칸 높이 = 골격(머리 + 보드 2행) — 공백 사유여도 칸이 줄지 않는다(CLS 0). -->
          <div class="shape">
            {#if !f.boards || f.boards.length === 0}
              <Blank reason={f.state.blank_reason ?? f.blank_reason} compact />
            {:else}
              {@const boards = f.boards}
              <div class="scroll">
                <table>
                  <caption class="visually-hidden">수급 — 외국인·기관 순매수, 행 = 보드 · 열 = 지표</caption>
                  <thead>
                    <tr>
                      <th scope="col">보드</th>
                      {#each METRICS as mt (mt.label)}<th scope="col" class="end">{mt.label}</th>{/each}
                    </tr>
                  </thead>
                  <tbody>
                    {#each boards as b, i (i)}
                      <tr use:tip={rowTip(b)}>
                        <th scope="row">{b.board}</th>
                        {#each METRICS as mt (mt.label)}<td class="end tnum {dir(mt.value(b))}">{mt.text(b)}</td>{/each}
                      </tr>
                    {/each}
                  </tbody>
                </table>
              </div>
              {#each unitNotes(f.boards) as n (n.state)}
                <p class="unit-note">
                  {#if n.state === 'unverified'}
                    <span class="flag" use:tip={n.reason}>단위 미확인</span> 외국인 누적({n.boards}) — 숫자 그대로(주·억 표기 없음)
                  {:else}
                    <span class="flag">단위 없음</span> 외국인 누적({n.boards}) — 숫자 그대로 · {n.reason}
                  {/if}
                </p>
              {/each}
            {/if}
          </div>
          <RowDefects defects={env.data.row_defects} prefixes={['$.data.flows']} />
        {/snippet}
      </TopicBody>
    {/if}
    {#if market !== 'US' && topic.env}
      {@const im = topic.env.data.investor_market}
      {#if im && im.status !== 'OK'}
        <p class="unit-note">시장 투자자 순매수(정산) — {im.blank_reason ?? im.status}</p>
      {:else if im}
        <p class="unit-note tnum">
          시장 투자자 순매수 {im.through_session ?? '—'} 정산(생산자 investor_flow) —
          {#each im.boards as b, i (b.board ?? i)}
            {@const last = b.rows.at(-1)}
            {i ? ' · ' : ''}{b.board ?? '—'} 외국인 {signedQty(last?.foreign_net_qty ?? null)} 기관 {signedQty(last?.institution_net_qty ?? null)} 개인 {signedQty(last?.individual_net_qty ?? null)}
          {/each}
          {#if !im.qty_unit_verified}<span class="flag" use:tip={im.unit_note ?? '단위 미검증'}>단위 미확인</span>{/if}
        </p>
      {/if}
    {/if}
    {#if market !== 'KR'}
      {@const sv = topic.env?.data.us_short_volume ?? null}
      {#if !embedded}<p class="us-none">미장 — {usReason}</p>{/if}
      {#if sv && sv.status === 'OK' && sv.totals}
        <p class="unit-note tnum" use:tip={sv.basis ?? ''}>
          별도 축(수급 아님) — FINRA 장외 공매도 거래량 비중 {sv.totals.short_ratio === null ? '—' : `${(sv.totals.short_ratio * 100).toFixed(1)}%`}
          · {sv.trade_date ?? '—'} · {sv.totals.symbols ?? '—'}종목{#if sv.sectors === null && sv.sectors_blank_reason} · 섹터별 없음({sv.sectors_blank_reason}){/if}{#if sv.source_stopped} · <span use:tip={sv.source_stopped}>원천 정지 — 약관, Public 자격 계정 대기</span>{/if}
        </p>
      {:else if sv}
        <p class="unit-note">별도 축 FINRA 공매도 거래량 — {sv.blank_reason ?? sv.status}</p>
      {/if}
    {/if}
  </div>
{/snippet}

<style>
  .stack {
    display: grid;
    gap: 10px;
    min-width: 0;
  }

  .emb {
    display: grid;
    gap: 8px;
    min-width: 0;
  }

  .eh {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 10px;
  }

  .en {
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink2);
  }

  .em {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .em.tone-warn {
    color: var(--ink);
  }

  .us-none {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .shape {
    min-height: calc(30px * 3);
    min-width: 0;
  }

  .scroll {
    overflow-x: auto;
    min-width: 0;
  }

  /* 열 폭은 내용대로(지표 이름 · 값 모두 한 줄) — 3/12 칸에도 들어가 가로 스크롤이 생기지 않는다. */
  table {
    width: 100%;
    border-collapse: collapse;
  }

  th,
  td {
    height: 30px;
    padding: 0 8px;
    text-align: left;
    white-space: nowrap;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
  }

  thead th {
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
  }

  tbody th {
    font-weight: 500;
    color: var(--ink);
  }

  tbody tr:last-child > * {
    border-bottom: 0;
  }

  .end {
    text-align: right;
  }

  td {
    font-family: var(--f-mono);
    color: var(--ink2);
  }

  /* 폰(2026-09-28 폰 점검 — 긴 열 이름 탓에 표가 가로로 밀림): 열 이름은 줄을 바꾸고 칸 여백을 줄여 390px 안에 든다. 값은 한 줄. */
  @media (max-width: 760px) {
    thead th {
      height: auto;
      padding-top: 4px;
      padding-bottom: 4px;
      white-space: normal;
      vertical-align: bottom;
      line-height: 1.3;
    }

    th,
    td {
      padding: 0 4px;
    }

    th:first-child {
      padding-left: 0;
    }

    td:last-child,
    th:last-child {
      padding-right: 0;
    }
  }

  .unit-note {
    margin-top: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  /* 단위 알림 = 흐린 글자 + 앞 호박 점(§4.6 2026-09-27 — 호박 글자 없음). */
  .flag {
    color: var(--ink2);
    border-bottom: 1px dotted currentColor;
  }

  .flag::before {
    content: '';
    display: inline-block;
    width: 6px;
    height: 6px;
    margin-right: 5px;
    border-radius: 50%;
    vertical-align: 1px;
    background: var(--warn);
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }
</style>
