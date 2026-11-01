<script lang="ts">
  /**
   * D 수급 — ui.sector_flow.v1 `flows.boards`(KOSPI·KOSDAQ). 표는 3행 × 5열(머리 + 보드 행, 열 = 보드 · 외국인 강도 · 기관 강도 ·
   * 외국인 순매수 5일 · 20일 — 2026-09-24 대표님 "수급은 지금 3행 5열로").
   * 강도 = 외국인·기관 순매수 **수량** 20거래일 z(단위 없음 — 그대로, 정의는 서버 `z_basis` 를 열 머리 툴팁으로).
   * 5일 · 20일 = 외국인 순매수 **금액** 합(서버 `unit` KRW · `unit_verified` 로만 억·조 표기, view.ts flowCum — 2026-10-25 정민님
   * "단위도 억원이라고 하니까 그냥 0으로만 표시되거든? 단위도 제대로 하자"). 검증 전 = "억" 없이 숫자 + 표 아래 "단위 미확인"(사유 툴팁) ·
   * 값이 없는 칸 = "—" + 서버 칸 사유(툴팁 — 금액이 하나도 없는 보드는 단위 알림 없음, view.ts flowUnitNotes). 정확한 원 값 · 기관 합 ·
   * 수량 합(천주) · 보드 상태(사전 말)는 행 툴팁.
   * 표 아래 기준 한 줄 = 금액 정산 세션 · 강도 기준 세션(둘이 다르면 둘 다).
   * 그 아래 = 생산자 investor_flow 시장 합계의 최근 정산 세션 투자자별 순매수(`investor_market` — 외국인 · 기관 · 개인 억, 연기금은 툴팁 ·
   * 백만원 단위가 검증되지 않았으면 숫자 + "단위 미확인"). 프로그램 매매는 이 원천(KIS 시장별 투자자매매동향)에 없어 싣지 않는다.
   * 미장은 투자자 수급 원천이 없어(`us_flows: null`) 흐린 한 줄 — 사유는 서버 `us_flows_blank_reason`(받기 전에는 §8 패리티 문구) ·
   * FINRA 장외 공매도 거래량 비중 한 줄(`us_short_volume` — "수급 아님" 별도 축, 한계 문장은 툴팁).
   * 행 클릭 → 이벤트 탭 수급 필터는 계약 공백이라 행을 누를 수 없다(plan/UI.md §13·§15 잔여).
   * 2026-10-25(승인 시안 BriefPC 띠 3): 투자자별 순매수는 보드마다 0 가운데 막대(외국인 · 기관 · 개인 — 막대 길이 = 그 보드 세 값 중 가장 큰
   * 절댓값 대비, 기하만) + 금액. 해석 문장은 서버 몫 — `investor_market.reading.boards[].text`(refdata.rs FLOW_READING_RULE: 누가 사고
   * 팔았는지 · 가장 큰 주체의 20세션 대비 규모 · 연속 · 누가 받았는지, 숫자 포함)를 보드마다 한 줄 그대로. 규칙 말은 툴팁.
   * 2026-11-01(시안 A — DESK-1101 §5-2 ②): 맨 위 = 보드마다 시장 이름(크게) + 투자자별 누적 순매수 꺾은선(FlowChart — 서버 하루 행을 날짜
   * 순으로 누적, 기울기로 매도 지속 · 횡보 · 가속), 그 아래 마지막 정산일 하루 막대와 서버 해석. 강도 · 5 · 20일 합 표는 그 아래 그대로.
   * 폰 = 보드 한 칸 선택(코스피 · 코스닥) + 그 보드 누적선 · 하루 막대.
   */
  import { errorText, reasonText } from '../../../blank';
  import { desk } from '../../../data/client.svelte';
  import { currentError, describeError } from '../../../data/protocol';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import SkTable from '../../../widgets/skeleton/SkTable.svelte';
  import { ZONES, zoneMeta, type ZoneId } from '../board';
  import TopicBody from '../TopicBody.svelte';
  import type { FlowBoard, InvestorFlowRow, InvestorMarket } from '../../../data/briefing';
  import { say } from '../../../glossary';
  import Segmented from '../../../widgets/Segmented.svelte';
  import FlowChart from '../FlowChart.svelte';
  import { flowCum, flowUnitNotes, krwMillion, kshares, stateLine, type ZoneLine } from '../view';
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

  const sign = (v: number) => (v > 0 ? '+' : v < 0 ? '−' : '');
  /** 단위를 모르는 원숫자(접미사 없음). */
  const signedRaw = (v: number | null) => (v === null ? '—' : `${sign(v)}${Math.abs(v).toLocaleString('ko-KR')}`);
  const z = (v: number | null) => (v === null ? '—' : `${sign(v)}${Math.abs(v).toFixed(2)}`);
  const dir = (v: number | null) => (v === null || v === 0 ? '' : v > 0 ? 'up' : 'down');
  const cum = (v: number | null, b: FlowBoard) => (v === null ? null : flowCum(v, b.unit, b.unit_verified));
  /** 금액 합 칸 글자(값 없으면 —). */
  const amount = (v: number | null, b: FlowBoard) => cum(v, b)?.text ?? '—';
  /** 수량 합(천주 — 서버 qty_unit 이 검증됐을 때만 단위를 붙인다). */
  const qty = (v: number | null, b: FlowBoard) =>
    v === null ? '—' : b.qty_unit === 'THOUSAND_SHARES' && b.qty_unit_verified === true ? kshares(v) : signedRaw(v);

  interface Metric {
    label: string;
    /** 서버 칸 이름(공백 사유 `cell_reasons` 의 키). */
    key: 'foreign_net_z20' | 'inst_net_z20' | 'foreign_cum5_krw' | 'foreign_cum20_krw';
    value: (b: FlowBoard) => number | null;
    text: (b: FlowBoard) => string;
  }

  /** 열 = 지표(3행 × 5열 — 머리 + KOSPI · KOSDAQ 행). */
  const METRICS: readonly Metric[] = [
    { label: '외국인 강도', key: 'foreign_net_z20', value: (b) => b.foreign_net_z20, text: (b) => z(b.foreign_net_z20) },
    { label: '기관 강도', key: 'inst_net_z20', value: (b) => b.inst_net_z20, text: (b) => z(b.inst_net_z20) },
    { label: '외국인 순매수 5일', key: 'foreign_cum5_krw', value: (b) => b.foreign_cum5_krw, text: (b) => amount(b.foreign_cum5_krw, b) },
    { label: '외국인 순매수 20일', key: 'foreign_cum20_krw', value: (b) => b.foreign_cum20_krw, text: (b) => amount(b.foreign_cum20_krw, b) },
  ];
  const isZ = (m: Metric) => m.key === 'foreign_net_z20' || m.key === 'inst_net_z20';

  /** 열 머리 툴팁 — 강도 = 서버 z 정의 · 금액 = 무엇의 합인지와 단위 근거(서버 문장). */
  function headTip(m: Metric, boards: readonly FlowBoard[]): string {
    if (isZ(m)) return boards.find((b) => b.z_basis)?.z_basis ?? reasonText(boards[0]?.cell_reasons.z_basis ?? boards[0]?.blank_reason ?? null);
    const basis = boards.find((b) => b.unit_basis)?.unit_basis;
    return `외국인 순매수 금액 — 최근 ${m.key === 'foreign_cum5_krw' ? 5 : 20}정산 거래일 합${basis ? ` · ${basis}` : ''}`;
  }
  /** 칸 툴팁 — 값이 없으면 서버 칸 사유, 금액이면 줄이지 않은 원 값. */
  function cellTip(m: Metric, b: FlowBoard): string | undefined {
    const v = m.value(b);
    if (v === null) return reasonText(b.cell_reasons[m.key] ?? b.blank_reason);
    return isZ(m) ? undefined : cum(v, b)?.exact;
  }
  /** 보드 머리 툴팁 — 상태·원천 · 금액 합(외국인·기관, 정산 세션) · 수량 합(강도 기준 세션). */
  function rowTip(b: FlowBoard): string {
    return [
      `${b.board} · ${b.state ? say('flowState', b.state) : reasonText(b.blank_reason)}`,
      `순매수 금액 ${b.amount_session ?? '—'} 정산까지 — 외국인 5일 ${amount(b.foreign_cum5_krw, b)} · 20일 ${amount(b.foreign_cum20_krw, b)} · 기관 5일 ${amount(b.institution_cum5_krw, b)} · 20일 ${amount(b.institution_cum20_krw, b)}`,
      `순매수 수량 ${b.flow_asof_session ?? '—'} 기준 — 외국인 5일 ${qty(b.foreign_cum5_kshares, b)} · 20일 ${qty(b.foreign_cum20_kshares, b)}`,
      ...(b.blank_reason ? [b.blank_reason] : []),
    ].join(' · ');
  }
  /** 표 아래 기준 줄 — 금액 정산 세션과 강도 기준 세션(같으면 한 번). 열의 정의는 화면 글자가 아니라 이 줄의 툴팁(BASIS_TIP). */
  function basisLine(boards: readonly FlowBoard[]): string {
    const days = (pick: (b: FlowBoard) => string | null) => [...new Set(boards.map((b) => pick(b) ?? '—'))].join('·');
    const amountDay = days((b) => b.amount_session);
    const zDay = days((b) => b.flow_asof_session);
    return amountDay === zDay ? `${amountDay} 정산 기준` : `금액 ${amountDay} 정산 · 강도 ${zDay} 기준`;
  }
  const BASIS_TIP = '외국인 순매수 5일 · 20일 = 그 기간 외국인 순매수 금액 합(억원) · 강도 = 순매수 수량이 최근 20거래일 평균에서 얼마나 벗어났는지(표준편차 배수, 0 = 평소)';

  /** 시장 투자자 순매수 한 줄의 투자자(외국인 · 기관 · 개인 — 연기금은 툴팁). */
  const INVESTORS = [
    { label: '외국인', key: 'foreign_net_value' },
    { label: '기관', key: 'institution_net_value' },
    { label: '개인', key: 'individual_net_value' },
  ] as const;
  /** 백만원 금액 → 억·조(서버 value_unit 이 KRW_MILLION 이고 검증됐을 때만), 아니면 원숫자. */
  const imAmount = (im: InvestorMarket, v: number | null) =>
    v === null ? '—' : im.value_unit === 'KRW_MILLION' && im.value_unit_verified ? krwMillion(v) : signedRaw(v);
  /** 누적선 색 — 외국인 = 강조 한 색(시장을 움직이는 주체), 기관 · 개인 = 무채색 두 단(FlowChart 와 같은 색). */
  const LINE_COLOR: Record<(typeof INVESTORS)[number]['key'], string> = {
    foreign_net_value: 'var(--pt)',
    institution_net_value: 'var(--ink)',
    individual_net_value: 'var(--ink3)',
  };
  /** 시장 이름(시안 A — 본문보다 크게 · 굵게). */
  const BOARD_NAME: Readonly<Record<string, string>> = { KOSPI: '코스피', KOSDAQ: '코스닥' };
  const boardName = (b: string | null) => (b === null ? '보드 이름 없음' : Object.hasOwn(BOARD_NAME, b) ? BOARD_NAME[b] : b);
  /** 폰에서 고른 보드(처음 = 첫 보드). */
  let phoneBoard = $state<string | null>(null);

  /** 투자자 한 줄 툴팁 — 보드별 정산일 · 연기금 · 단위 근거 · 원천에 없는 칸. */
  function imTip(im: InvestorMarket): string {
    const per = im.boards.map((b) => {
      const last: InvestorFlowRow | undefined = b.rows.at(-1);
      return `${b.board ?? '—'} ${last?.date ?? '—'} 연기금 ${imAmount(im, last?.pension_net_value ?? null)}`;
    });
    return [...per, im.unit_note ?? '단위 근거 없음', '프로그램 매매 — 이 원천(KIS 시장별 투자자매매동향)에 없음'].join(' · ');
  }
</script>

{#if embedded}
  <div class="emb">
    <p class="eh">
      <span class="en">수급</span>
      {#if typeof meta === 'string'}<span class="em">{meta}</span>{:else}<span class="em tone-{meta.tone}" use:tip={meta.tip}>{meta.text}</span>{/if}
    </p>
    {@render flowBody(false)}
  </div>
{:else}
  <!-- 폰 메인 = 투자자별 순매수 첫 보드 막대(승인 시안 Main "수급 · 코스피"), 보드 표 · 단위 각주 · 해석은 [전체 보기] 시트. -->
  <Zone id={ID} title={ZONES[ID].title} {meta} {folded} {ontoggle}>
    {#snippet body(brief)}{@render flowBody(brief)}{/snippet}
  </Zone>
{/if}

{#snippet boardFlow(im: InvestorMarket, b: InvestorMarket['boards'][number], brief: boolean)}
  {@const last = b.rows.at(-1) ?? null}
  {@const vals = INVESTORS.map((g) => (last ? last[g.key] : null))}
  {@const max = Math.max(0, ...vals.map((v) => (v === null ? 0 : Math.abs(v))))}
  {@const text = im.reading?.boards.find((r) => r.board === b.board)?.text ?? null}
  <div class="bd" use:tip={imTip(im)}>
    {#if !brief}
      <p class="bn">{boardName(b.board)}<span class="bs">투자자별 {b.rows.length}세션 누적 순매수{#if !im.value_unit_verified} · <span class="flag" use:tip={im.unit_note ?? '단위 미검증'}>단위 미확인</span>{/if}</span></p>
    {/if}
    <p class="lg">{#each INVESTORS as g (g.key)}<span><i style:background={LINE_COLOR[g.key]}></i>{g.label}</span>{/each}</p>
    <FlowChart board={boardName(b.board)} rows={b.rows} verified={im.value_unit === 'KRW_MILLION' && im.value_unit_verified} w={brief ? 340 : 640} h={brief ? 150 : 168} />
    <ul class="bars">
      {#each INVESTORS as g, k (g.key)}
        {@const v = vals[k]}
        {@const w = v === null || max === 0 ? 0 : (Math.abs(v) / max) * 50}
        <li>
          <span class="who">{g.label}</span>
          <span class="track" aria-hidden="true"><span class="axis"></span>{#if v !== null && w > 0}<span class="fill {dir(v)}" style:left={v >= 0 ? '50%' : `${50 - w}%`} style:width="{w}%"></span>{/if}</span>
          <span class="amt tnum {dir(v)}">{imAmount(im, v)}</span>
        </li>
      {/each}
    </ul>
    <p class="unit-note">{last?.date ? `${last.date.slice(5).replace('-', '.')} 하루 순매수` : '하루 순매수 — 날짜 없음'}</p>
    <!-- 해석 = 서버 문장 그대로(문장 없는 보드는 그리지 않는다 — 2026-10-26). -->
    {#if !brief && text}<p class="rd" use:tip={im.reading?.rule_text ?? null}>{text}</p>{/if}
  </div>
{/snippet}

{#snippet flowBody(brief: boolean)}
  <div class="stack">
    {#if market !== 'US' && topic.env}
      {@const im = topic.env.data.investor_market}
      {#if im && im.status !== 'OK'}
        <p class="unit-note" use:tip={im.blank_reason ?? im.status}>투자자별 순매수 없음</p>
      {:else if im && im.boards.length}
        {#if brief}
          <!-- 폰(시안 A todayPhone) = 보드 한 칸 선택(코스피 · 코스닥) + 그 보드 누적선 · 하루 막대. 해석 · 강도 표는 [전체 보기] 시트. -->
          {@const pick = im.boards.find((x) => x.board === phoneBoard) ?? im.boards[0]}
          <Segmented label="수급 보드" options={im.boards.map((x) => ({ id: x.board ?? '', label: boardName(x.board) }))} value={pick.board ?? ''} onchange={(id) => (phoneBoard = id)} />
          {@render boardFlow(im, pick, true)}
        {:else}
          <div class="boards">
            {#each im.boards as b, i (b.board ?? i)}{@render boardFlow(im, b, false)}{/each}
          </div>
        {/if}
      {/if}
    {/if}
    {#if market !== 'US' && !brief}
      <TopicBody state={topic} topic="sectorFlow">
        {#snippet skeleton()}<SkTable caption="수급 — 외국인·기관(KOSPI·KOSDAQ)" columns={[{ label: '보드' }, ...METRICS.map((m) => ({ label: m.label, align: 'end' as const }))]} rows={2} />{/snippet}
        {#snippet children(env)}
          {@const f = env.data.flows}
          <!-- 칸 높이 = 골격(머리 + 보드 2행) — 공백 사유여도 칸이 줄지 않는다(CLS 0). -->
          <div class="shape">
            {#if !f.boards || f.boards.length === 0}
              <p class="unit-note" use:tip={f.state.blank_reason ?? f.blank_reason ?? null}>보드별 수급 없음</p>
            {:else}
              {@const boards = f.boards}
              <div class="scroll">
                <table>
                  <caption class="visually-hidden">수급 — 외국인·기관 강도(순매수 수량, 20거래일 평균 대비)와 외국인 순매수 금액 5·20일 합, 행 = 보드 · 열 = 지표</caption>
                  <thead>
                    <tr>
                      <th scope="col">보드</th>
                      {#each METRICS as mt (mt.label)}<th scope="col" class="end" use:tip={headTip(mt, boards)}>{mt.label}</th>{/each}
                    </tr>
                  </thead>
                  <tbody>
                    {#each boards as b, i (i)}
                      <tr use:tip={rowTip(b)}>
                        <th scope="row">{b.board}</th>
                        {#each METRICS as mt (mt.label)}<td class="end tnum {dir(mt.value(b))}" use:tip={cellTip(mt, b) ?? null}>{mt.text(b)}</td>{/each}
                      </tr>
                    {/each}
                  </tbody>
                </table>
              </div>
              <p class="unit-note" use:tip={BASIS_TIP}>{basisLine(boards)}</p>
              {#each flowUnitNotes(boards) as n (n.state)}
                <p class="unit-note">
                  {#if n.state === 'unverified'}
                    <span class="flag" use:tip={n.reason}>단위 미확인</span> 외국인 순매수 금액({n.boards}) — 숫자 그대로("억" 표기 없음)
                  {:else}
                    <span class="flag">단위 없음</span> 외국인 순매수 금액({n.boards}) — 숫자 그대로 · {n.reason}
                  {/if}
                </p>
              {/each}
            {/if}
          </div>
        {/snippet}
      </TopicBody>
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
    font-size: var(--fs-14);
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
    font-size: var(--fs-14);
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
    font-size: var(--fs-14);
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

  .rd {
    font-size: var(--fs-12);
    line-height: 1.5;
    color: var(--ink2);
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

  /* 보드 두 칸(코스피 | 코스닥) — 시장 이름 크게, 그 아래 범례 · 누적선 · 하루 막대 · 서버 해석(시안 A flowsBlock). */
  .boards {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 24px 32px;
    min-width: 0;
  }

  .bd {
    display: grid;
    gap: 6px;
    align-content: start;
    min-width: 0;
  }

  .bn {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 10px;
    margin: 0;
    font-size: 17px;
    font-weight: 600;
    color: var(--ink);
  }

  .bs {
    font-size: var(--fs-12);
    font-weight: 400;
    color: var(--ink3);
  }

  .lg {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
    margin: 0;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .lg i {
    display: inline-block;
    width: 14px;
    height: 2px;
    margin-right: 5px;
    vertical-align: 3px;
  }

  @media (max-width: 1100px) {
    .boards {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  /* 투자자별 막대(시안 BriefPC) — 0 가운데, 오름 빨강 · 내림 파랑. */
  .bars {
    display: grid;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .bars li {
    display: grid;
    grid-template-columns: 64px minmax(0, 1fr) 96px;
    align-items: center;
    gap: 12px;
    height: 30px;
    font-size: var(--fs-14);
  }

  .track {
    position: relative;
    height: 10px;
  }

  .axis {
    position: absolute;
    left: 50%;
    top: -6px;
    bottom: -6px;
    border-left: 1px solid var(--line2);
  }

  .fill {
    position: absolute;
    top: 0;
    height: 10px;
    border-radius: 2px;
    background: var(--ink3);
  }

  .fill.up {
    background: var(--up);
  }

  .fill.down {
    background: var(--down);
  }

  .bars .amt {
    text-align: right;
  }
</style>
