<script lang="ts">
  /**
   * 장중 수급 패널(DESK-1018 §3.5 C6 — 종목분석 수급·시장 절 맨 위, 일별 투자자 수급 위). 서버 `ui.instrument_flow_intraday.v1` 그대로:
   * 요약 한 줄 → 투자자(국장: 외국계 창구 · 프로그램 순매수 선 + 추정 가집계 점 — 차수는 KIS 입력 구분 코드, 시각 = 처음 받은 시각) →
   * 체결강도 · 체결 주도 거래량(분) → 대량체결 테이프(시각 · 가격 · 수량 · 금액 · 주도 방향) → 10단 잔량 변화(합계 선 + 단별 증감 열지도).
   * 미장은 같은 자리에 시장이 원천을 가진 것만 — 투자자 유형별 구획은 그리지 않는다(원천이 없는 시장, 정민님 10-19), FINRA 공매도는 "원천 정지" 사유 그대로.
   * 체결 주도 방향(매수/매도)과 투자자 유형은 다른 축이라 다른 줄 · 이름표로 둔다(같은 색 축에 섞지 않음 — §1.4).
   * 프로그램 금액 = 서버 정수(원, 단위 근거 = 툴팁)를 억으로 표기. 옛 서버(단위 null)면 원문 숫자 + "단위 미확인"으로만(돈으로 보이지 않는다).
   * 화면이 하는 계산 = 선 · 막대 · 칸 좌표뿐(값 · 판정은 서버). 다시 받기 = 부모(AnalysisPage)의 15초 주기 조회.
   */
  import type { FlowIntradayEnvelope, HeatRow, InvestorLine } from '../../data/flowIntraday';
  import { heatScale, sharesText } from '../../data/flowIntraday';
  import { krw100m } from '../brief/view';
  import type { FetchError } from '../../data/protocol';
  import { describeError } from '../../data/protocol';
  import { say } from '../../glossary';
  import { tip } from '../../shell/tooltip.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import Mark from '../../widgets/state/Mark.svelte';
  import Unsupported from '../../widgets/state/Unsupported.svelte';
  import Sheet from '../../shell/Sheet.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import { viewport } from '../../shell/viewport.svelte';

  let {
    market,
    env,
    error = null,
    pending = false,
    onretry,
  }: { market: 'KR' | 'US'; env: FlowIntradayEnvelope | null; error?: FetchError | null; pending?: boolean; onretry?: () => void } = $props();

  const d = $derived(env?.data ?? null);
  /** 대량체결 테이프 — 처음 20건만, [전체 n건]으로 펼친다(2026-10-25 — 100건 넘게 펼쳐져 수급 탭이 길어지던 것). */
  const TAPE_N = 20;
  let tapeAll = $state(false);
  /** 잔량 변화 열지도 — 최신 30분만, [전체 n분]으로 펼친다(같은 까닭 — 열이 수급 탭 끝까지 늘어나던 것). */
  const HEAT_N = 30;
  /** 원문 숫자에 자릿수 쉼표만(단위 환산 없음 — 단위는 서버가 미확인으로 보냄). 숫자 꼴이 아니면 원문 그대로. */
  /** 매수 · 매도 금액(부호 없음 — 억 표기만). */
  const unsigned = (won: number) => krw100m(Math.abs(won)).replace(/^\+/, '');
  const groupRaw = (raw: string | null) => (raw === null ? '—' : /^-?\d+$/.test(raw) ? BigInt(raw).toLocaleString('ko-KR') : raw);
  let heatAll = $state(false);
  const MKT = $derived(market === 'KR' ? '국장' : '미장');

  /** `HH:MM[:SS]` → 그날 분(배치 기하만). */
  const minuteOf = (t: string) => {
    const [h, m, s] = t.split(':').map(Number);
    return h * 60 + m + (s ?? 0) / 60;
  };

  const W = 320;
  const H = 72;
  /** 투자자 두 선(같은 시간축 · 같은 주 단위) 좌표. */
  const investorLines = $derived.by(() => {
    if (!d) return null;
    const series: { key: string; label: string; rows: InvestorLine[] }[] = [
      { key: 'fm', label: '외국계 창구 순매수', rows: d.investor.foreign_member },
      { key: 'pg', label: '프로그램 순매수', rows: d.investor.program },
    ];
    const pts = series.flatMap((s) => s.rows.filter((r) => r.net_qty !== null && /^\d\d:\d\d/.test(r.time)).map((r) => ({ x: minuteOf(r.time), y: r.net_qty as number })));
    if (pts.length < 2) return null;
    const x0 = Math.min(...pts.map((p) => p.x));
    const x1 = Math.max(...pts.map((p) => p.x));
    const lo = Math.min(0, ...pts.map((p) => p.y));
    const hi = Math.max(0, ...pts.map((p) => p.y));
    const sx = (x: number) => ((x - x0) / (x1 - x0 || 1)) * W;
    const sy = (y: number) => H - 4 - ((y - lo) / (hi - lo || 1)) * (H - 8);
    return {
      zero: sy(0),
      lines: series.map((s) => ({
        key: s.key,
        label: s.label,
        d: s.rows
          .filter((r) => r.net_qty !== null && /^\d\d:\d\d/.test(r.time))
          .map((r, i) => `${i === 0 ? 'M' : 'L'}${sx(minuteOf(r.time)).toFixed(1)} ${sy(r.net_qty as number).toFixed(1)}`)
          .join(' '),
      })),
      from: d.investor.foreign_member[0]?.time ?? d.investor.program[0]?.time ?? '',
      to: (d.investor.foreign_member.at(-1) ?? d.investor.program.at(-1))?.time ?? '',
    };
  });

  /** 체결강도 선(국장) · 매수/매도 막대(분) 좌표. */
  const strength = $derived.by(() => {
    if (!d || d.strength.minutes.length === 0) return null;
    const rows = d.strength.minutes;
    const n = rows.length;
    const bw = W / n;
    const vmax = Math.max(1, ...rows.map((r) => Math.max(r[2], r[3])));
    const cttr = rows.map((r) => r[1]).filter((v): v is number => v !== null);
    const lo = cttr.length ? Math.min(...cttr) : 0;
    const hi = cttr.length ? Math.max(...cttr) : 1;
    const line = cttr.length >= 2
      ? rows
          .map((r, i) => (r[1] === null ? null : `${(i * bw + bw / 2).toFixed(1)} ${(H / 2 - 2 - ((r[1] - lo) / (hi - lo || 1)) * (H / 2 - 6)).toFixed(1)}`))
          .filter((p): p is string => p !== null)
          .map((p, i) => `${i === 0 ? 'M' : 'L'}${p}`)
          .join(' ')
      : null;
    return {
      bw,
      bars: rows.map((r, i) => ({ x: i * bw, buy: (r[2] / vmax) * (H / 2 - 4), sell: (r[3] / vmax) * (H / 2 - 4), label: `${r[0]} · 매수 주도 ${r[2].toLocaleString('ko-KR')} · 매도 주도 ${r[3].toLocaleString('ko-KR')}${r[1] !== null ? ` · 체결강도 ${r[1].toFixed(2)}` : ''}` })),
      line,
      from: rows[0][0],
      to: rows[n - 1][0],
    };
  });

  const heatMax = $derived(d ? heatScale(d.depth.heatmap) : 0);
  const heatTone = (v: number | null) => (v === null || heatMax === 0 ? 0 : Math.min(1, Math.abs(v) / heatMax));
  const heatCell = (v: number | null) => (v === null ? '—' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toLocaleString('ko-KR')}`);
  const heatRows = (rows: readonly HeatRow[]) => [...rows].reverse();

  const statusMark = (status: string, reason: string | null) => (status === 'LIVE' ? null : `${say('flowStatus', status, status)}${reason ? ` — ${reason}` : ''}`);
  const ratioText = (raw: string | null) => (raw === null ? '—' : `${(Number(raw) * 100).toFixed(1)}%`);

  type FlowData = NonNullable<FlowIntradayEnvelope['data']>;
  const phone = $derived(viewport.narrow);
  type Blk = 'inv' | 'str' | 'large' | 'depth' | 'short';
  let blk = $state<Blk | null>(null);
  let blkOpen = $state(false);
  function openBlk(k: Blk) {
    blk = k;
    blkOpen = true;
  }
  /** 폰 투자자 수급 행의 회색 줄 — 상태 표지 · 빈 사유 · 프로그램 금액(서버 값). */
  function invLine(d: FlowData): string {
    if (d.investor.status === 'NOT_IN_MARKET') return d.investor.blank_reason ?? '시장이 공개하지 않음';
    if (d.investor.blank_reason) return d.investor.blank_reason;
    const last = d.investor.program.at(-1);
    if (d.investor.amount_unit === 'KRW' && last?.net_amount_krw !== null && last?.net_amount_krw !== undefined) return `프로그램 순매수 금액 ${krw100m(last.net_amount_krw)} · ${last.time} 기준`;
    return investorLines ? `외국계 창구 · 프로그램 순매수 ${investorLines.from}–${investorLines.to}` : '시간대 점이 둘 미만';
  }
</script>

<section class="fip" aria-labelledby="fip-title">
  <h3 id="fip-title" class="sub">장중 수급</h3>
  {#if !d}
    {#if error}
      <p class="err">장중 수급을 받지 못함 — {describeError(error)} {#if onretry}<button type="button" class="retry" onclick={onretry}>다시</button>{/if}</p>
    {:else}
      <p class="dim">{pending ? '장중 수급 받는 중' : '종목 없음'}</p>
    {/if}
  {:else}
    {#if error}<p class="err">갱신 실패 — {describeError(error)} · 아래는 마지막으로 받은 값</p>{/if}
    <p class="summary">
      {#if market === 'KR'}
        <span class="fact" use:tip={d.summary.reasons.foreign_member_net_qty}><span class="k">외국계</span><b class="tnum" class:up={(d.summary.foreign_member_net_qty ?? 0) > 0} class:down={(d.summary.foreign_member_net_qty ?? 0) < 0}>{sharesText(d.summary.foreign_member_net_qty)}</b></span>
        <span class="fact" use:tip={d.summary.reasons.program_net_qty}><span class="k">프로그램</span><b class="tnum" class:up={(d.summary.program_net_qty ?? 0) > 0} class:down={(d.summary.program_net_qty ?? 0) < 0}>{sharesText(d.summary.program_net_qty)}</b></span>
        <span class="fact" use:tip={d.summary.reasons.cttr_last}><span class="k">체결강도</span><b class="tnum">{d.summary.cttr_last ?? '—'}</b></span>
      {:else}
        <span class="fact" use:tip={d.summary.reasons.buy_ratio_session ?? d.rules.strength ?? null}><span class="k">매수 주도 비율(세션)</span><b class="tnum">{ratioText(d.summary.buy_ratio_session)}</b>{#if d.strength.direction_unverified}<Mark reason={say('flowSideSource', 'BIVL_ASVL_DELTA')} tone="muted" label="방향" />{/if}</span>
      {/if}
      <span class="fact" use:tip={d.summary.reasons.large_net ?? d.rules.large_print ?? null}><span class="k">대량 매수 − 매도</span><b class="tnum" class:up={(d.summary.large_net ?? 0) > 0} class:down={(d.summary.large_net ?? 0) < 0}>{d.summary.large_net === null ? '—' : `${d.summary.large_buy ?? 0} − ${d.summary.large_sell ?? 0}`}</b></span>
      {#if d.session_state}<span class="k">{say('priceSession', d.session_state, d.session_state)}</span>{/if}
    </p>

    {#if phone}
      <!-- 폰(정민님 10-26): 블록마다 한 행 — 누르면 아래 시트에 데스크와 같은 블록(선 · 막대 · 테이프 · 열지도). -->
      <div class="prows">
        {#if market === 'KR'}
          <PhoneRow title="투자자 수급" line={invLine(d)} note={d.investor.date} label="투자자 수급 자세히" onopen={() => openBlk('inv')} />
        {/if}
        <PhoneRow
          title={market === 'KR' ? '체결강도 · 체결 주도 거래량' : '체결 주도 거래량'}
          line={d.strength.blank_reason ?? (strength ? `${strength.from}–${strength.to} · 분 단위` : '분 단위 값 없음')}
          value={market === 'KR' ? (d.strength.cttr_last ?? null) : ratioText(d.summary.buy_ratio_session)}
          note={market === 'KR' ? '체결강도' : '매수 주도 비율'}
          label="체결 자세히"
          onopen={() => openBlk('str')}
        />
        <PhoneRow
          title="대량체결"
          line={d.large_prints.blank_reason ?? (d.large_prints.rows.length ? `최근 ${d.large_prints.rows[0].time} · ${say('flowSide', d.large_prints.rows[0].side, d.large_prints.rows[0].side)}` : '이 세션 대량체결 0건')}
          value={d.large_prints.blank_reason ? null : `${d.large_prints.rows.length}건`}
          note={d.large_prints.date}
          label="대량체결 자세히"
          onopen={() => openBlk('large')}
        />
        <PhoneRow
          title="호가 잔량 변화"
          line={d.depth.blank_reason ?? `10단 합계 매수 ${d.depth.bid_total?.toLocaleString('ko-KR') ?? '—'} · 매도 ${d.depth.ask_total?.toLocaleString('ko-KR') ?? '—'}`}
          value={d.depth.blank_reason || !d.depth.heatmap.length ? null : `${d.depth.heatmap.length}분`}
          note={d.depth.blank_reason || !d.depth.heatmap.length ? null : '단별 증감'}
          label="호가 잔량 변화 자세히"
          onopen={() => openBlk('depth')}
        />
        {#if market === 'US'}
          <PhoneRow title="공매도량(Reg SHO 일별)" line={d.short_volume.blank_reason} label="공매도량 자세히" onopen={() => openBlk('short')} />
        {/if}
      </div>
      {#if blk}
        <Sheet open={blkOpen} onclose={() => (blkOpen = false)} label="장중 수급 블록">
          <div class="sb">
            {#if blk === 'inv'}{@render invBlk(d)}{:else if blk === 'str'}{@render strBlk(d)}{:else if blk === 'large'}{@render largeBlk(d)}{:else if blk === 'depth'}{@render depthBlk(d)}{:else}{@render shortBlk(d)}{/if}
          </div>
        </Sheet>
      {/if}
    {:else}
    <div class="blocks">
      <!-- 투자자(국장만 — 미장은 투자자 유형별 원천이 없어 구획을 그리지 않는다) -->
      {#if market === 'KR'}
      <div class="blk">{@render invBlk(d)}</div>
      {/if}

      <!-- 체결강도 -->
      <div class="blk">{@render strBlk(d)}</div>

      <!-- 대량체결 -->
      <div class="blk">{@render largeBlk(d)}</div>

      <!-- 호가 잔량 변화 -->
      <div class="blk">{@render depthBlk(d)}</div>

      {#if market === 'US'}
        <div class="blk">{@render shortBlk(d)}</div>
      {/if}
    </div>
    {/if}
  {/if}
</section>

{#snippet invBlk(d: FlowData)}
        <h4 class="bt">투자자 수급{#if d.investor.date}<span class="k"> · {d.investor.date}</span>{/if}{#if statusMark(d.investor.status, d.investor.status_reason)}<Mark reason={statusMark(d.investor.status, d.investor.status_reason) ?? ''} tone={d.investor.status === 'STALE' ? 'warn' : 'muted'} label="투자자 수급" />{/if}</h4>
        {#if d.investor.status === 'NOT_IN_MARKET'}
          <Unsupported market={MKT} reason={d.investor.blank_reason ?? '시장이 공개하지 않음'} />
        {:else if d.investor.blank_reason}
          <Blank reason={d.investor.blank_reason} compact />
        {:else}
          {#if investorLines}
            <svg class="chart" viewBox="0 0 {W} {H}" preserveAspectRatio="none" role="img" aria-label="외국계 창구 · 프로그램 순매수(주) {investorLines.from}–{investorLines.to}">
              <line class="zero" x1="0" x2={W} y1={investorLines.zero} y2={investorLines.zero} />
              {#each investorLines.lines as l (l.key)}<path class="ln {l.key}" d={l.d} vector-effect="non-scaling-stroke"><title>{l.label}</title></path>{/each}
            </svg>
            <p class="legend"><span class="sw fm"></span>외국계 창구 순매수(주) <span class="sw pg"></span>프로그램 순매수(주) <span class="k">{investorLines.from}–{investorLines.to}</span></p>
          {:else}
            <p class="dim">시간대 점이 둘 미만 — 선을 그릴 수 없음(외국계 {d.investor.foreign_member.length} · 프로그램 {d.investor.program.length}점)</p>
          {/if}
          {#if d.investor.program.length > 0}
            {@const last = d.investor.program.at(-1)}
            {#if d.investor.amount_unit === 'KRW' && last?.net_amount_krw !== null && last?.net_amount_krw !== undefined}
              <p class="line" use:tip={d.investor.amount_unit_basis}>
                프로그램 순매수 금액 <b class="tnum" class:up={last.net_amount_krw > 0} class:down={last.net_amount_krw < 0}>{krw100m(last.net_amount_krw)}</b>
                {#if last.buy_amount_krw !== null && last.sell_amount_krw !== null}<span class="k tnum">매수 {unsigned(last.buy_amount_krw)} · 매도 {unsigned(last.sell_amount_krw)} · {last.time} 기준</span>{/if}
              </p>
            {:else}
              <p class="line" use:tip={d.investor.amount_unit_blank_reason}>프로그램 금액(원문) <b class="tnum">{groupRaw(last?.net_amount_raw ?? null)}</b> <span class="k">단위 미확인 — 서버 갱신 전</span></p>
            {/if}
          {/if}
          {#if d.investor.estimate.length > 0}
            <p class="line">
              <span class="k">추정 가집계(잠정)</span>
              {#each d.investor.estimate as e (e.slot)}
                <span class="est" use:tip={`입력 구분 ${e.slot}(KIS 코드 그대로) · 처음 받은 시각 ${e.received_at ?? '—'}`}>
                  {e.slot}차 외국인 <b class="tnum">{sharesText(e.foreign_net_qty)}</b> · 기관 <b class="tnum">{sharesText(e.institution_net_qty)}</b>
                </span>
              {/each}
            </p>
          {/if}
        {/if}
{/snippet}

{#snippet strBlk(d: FlowData)}
        <h4 class="bt">{market === 'KR' ? '체결강도 · 체결 주도 거래량' : '체결 주도 거래량'}{#if d.strength.date}<span class="k"> · {d.strength.date}</span>{/if}{#if statusMark(d.strength.status, d.strength.status_reason)}<Mark reason={statusMark(d.strength.status, d.strength.status_reason) ?? ''} tone="muted" label="체결" />{/if}</h4>
        {#if d.strength.blank_reason}
          <Blank reason={d.strength.blank_reason} compact />
        {:else if strength}
          <svg class="chart" viewBox="0 0 {W} {H}" preserveAspectRatio="none" role="img" aria-label="분 단위 매수·매도 주도 거래량{strength.line ? '과 체결강도' : ''} {strength.from}–{strength.to}">
            {#each strength.bars as b, i (i)}
              <rect class="buy" x={b.x} y={H - 2 - b.buy} width={Math.max(0.5, strength.bw - 0.5)} height={b.buy}><title>{b.label}</title></rect>
              <rect class="sell" x={b.x} y={H / 2 + 2} width={Math.max(0.5, strength.bw - 0.5)} height={b.sell}><title>{b.label}</title></rect>
            {/each}
            {#if strength.line}<path class="ln cttr" d={strength.line} vector-effect="non-scaling-stroke" />{/if}
          </svg>
          <p class="legend">
            <span class="sw buy"></span>매수 주도 <span class="sw sell"></span>매도 주도{#if strength.line} <span class="sw cttr"></span>체결강도{/if}
            <span class="k">{strength.from}–{strength.to} · {say('flowSideSource', d.strength.side_source, d.strength.side_source ?? '')}</span>
          </p>
        {/if}
{/snippet}

{#snippet largeBlk(d: FlowData)}
        <h4 class="bt" use:tip={d.rules.large_print ?? null}>대량체결{#if d.large_prints.date}<span class="k"> · {d.large_prints.date}</span>{/if}{#if statusMark(d.large_prints.status, d.large_prints.status_reason)}<Mark reason={statusMark(d.large_prints.status, d.large_prints.status_reason) ?? ''} tone="muted" label="대량체결" />{/if}</h4>
        {#if d.large_prints.blank_reason}
          <Blank reason={d.large_prints.blank_reason} compact />
        {:else if d.large_prints.rows.length === 0}
          <p class="dim">이 세션 대량체결 0건</p>
        {:else}
          <table class="tape">
            <thead><tr><th>시각</th><th class="r">가격</th><th class="r">수량</th><th class="r">금액</th><th>주도</th></tr></thead>
            <tbody>
              {#each tapeAll ? d.large_prints.rows : d.large_prints.rows.slice(0, TAPE_N) as r, i (i)}
                <tr>
                  <td class="tnum">{r.time}</td>
                  <td class="tnum r">{Number(r.price).toLocaleString('ko-KR')}</td>
                  <td class="tnum r">{r.qty.toLocaleString('ko-KR')}</td>
                  <td class="tnum r">{Number(r.amount).toLocaleString('ko-KR')}{market === 'KR' ? '원' : ' USD'}</td>
                  <td use:tip={`${say('flowSideSource', r.side_source, r.side_source)} · ${say('flowPrintRule', r.rule, r.rule)}`} class:up={r.side === 'BUY'} class:down={r.side === 'SELL'}>{say('flowSide', r.side, r.side)}</td>
                </tr>
              {/each}
            </tbody>
          </table>
          {#if d.large_prints.rows.length > TAPE_N}
            <button type="button" class="more-t" aria-expanded={tapeAll} onclick={() => (tapeAll = !tapeAll)}>{tapeAll ? '처음 20건만' : `전체 ${d.large_prints.rows.length}건`}</button>
          {/if}
          {#if d.large_prints.cut > 0}<p class="dim">더 이른 {d.large_prints.cut}건은 싣지 않음(최신 {d.large_prints.rows.length}건)</p>{/if}
        {/if}
{/snippet}

{#snippet depthBlk(d: FlowData)}
        <h4 class="bt">호가 잔량 변화{#if d.depth.date}<span class="k"> · {d.depth.date}</span>{/if}{#if statusMark(d.depth.status, d.depth.status_reason)}<Mark reason={statusMark(d.depth.status, d.depth.status_reason) ?? ''} tone="muted" label="호가" />{/if}</h4>
        {#if d.depth.blank_reason}
          <Blank reason={d.depth.blank_reason} compact />
        {:else}
          <p class="line"><span class="k">10단 합계</span> 매수 <b class="tnum">{d.depth.bid_total?.toLocaleString('ko-KR') ?? '—'}</b> · 매도 <b class="tnum">{d.depth.ask_total?.toLocaleString('ko-KR') ?? '—'}</b></p>
          {#if d.depth.heatmap.length > 0}
            <div class="heat-wrap">
              <table class="heat" aria-label="단별 잔량 증감(앞 분 대비, 최신 위) — 왼쪽 매수 1–10단 · 오른쪽 매도 1–10단">
                <thead>
                  <!-- 머리 = 묶음(매수 · 매도) 한 줄 + 단 번호 한 줄 — "매수10" 스무 칸을 12px 로 쓰면 칸 폭이 넘쳐(2026-11-02 글자 하한 12px). -->
                  <tr><th rowspan="2">분</th><th class="grp" colspan="10">매수 10–1단</th><th class="grp" colspan="10">매도 1–10단</th></tr>
                  <tr>{#each Array.from({ length: 10 }, (_, k) => 10 - k) as k (k)}<th class="lv">{k}</th>{/each}{#each Array.from({ length: 10 }, (_, k) => k + 1) as k (k)}<th class="lv">{k}</th>{/each}</tr>
                </thead>
                <tbody>
                  {#each heatAll ? heatRows(d.depth.heatmap) : heatRows(d.depth.heatmap).slice(0, HEAT_N) as h (h.time)}
                    <tr>
                      <th class="tnum" use:tip={`최우선 매수 ${h.best_bid ?? '—'} · 매도 ${h.best_ask ?? '—'}`}>{h.time}</th>
                      {#each [...h.bid].reverse() as v, k (k)}<td class="hc" class:pos={(v ?? 0) > 0} class:neg={(v ?? 0) < 0} style:--a={heatTone(v)} use:tip={heatCell(v)}></td>{/each}
                      {#each h.ask as v, k (k)}<td class="hc" class:pos={(v ?? 0) > 0} class:neg={(v ?? 0) < 0} style:--a={heatTone(v)} use:tip={heatCell(v)}></td>{/each}
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
            {#if d.depth.heatmap.length > HEAT_N}
              <button type="button" class="more-t" aria-expanded={heatAll} onclick={() => (heatAll = !heatAll)}>{heatAll ? '최신 30분만' : `전체 ${d.depth.heatmap.length}분`}</button>
            {/if}
            <p class="legend"><span class="k">칸 = 앞 분 대비 잔량 증감(진할수록 큼 · 늘면 빨강 · 줄면 파랑) · 단 위치 기준</span></p>
          {/if}
        {/if}
{/snippet}

{#snippet shortBlk(d: FlowData)}
          <h4 class="bt">공매도량(Reg SHO 일별)</h4>
          <Blank reason={d.short_volume.blank_reason} compact />
{/snippet}


<style>
  .fip {
    margin-bottom: var(--sp-16);
    /* 받는 중 한 줄 → 네 블록으로 바뀔 때 아래 일별 수급이 덜 움직이게(높이는 견본 기준 추정 — 실측 전). */
    min-height: 340px;
  }
  .sub {
    margin: 14px 0 var(--sp-8);
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
  }
  .summary {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-4) var(--sp-16);
    margin: 0 0 var(--sp-12);
    font-size: var(--fs-13);
  }
  .fact {
    display: inline-flex;
    gap: var(--sp-4);
    align-items: baseline;
  }
  .k,
  .legend {
    color: var(--ink3);
    font-size: var(--fs-12);
  }
  .blocks {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(320px, 100%), 1fr));
    gap: var(--sp-16) var(--sp-24);
  }
  .bt {
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink2);
    margin: 0 0 var(--sp-4);
    display: flex;
    gap: var(--sp-4);
    align-items: baseline;
  }
  .chart {
    display: block;
    width: 100%;
    height: 72px;
    overflow: visible;
  }
  .zero {
    stroke: var(--line2);
    stroke-width: 1;
  }
  .ln {
    fill: none;
    stroke-width: 1.4;
  }
  .ln.fm {
    stroke: var(--ink);
  }
  .ln.pg {
    stroke: var(--ink3);
    stroke-dasharray: 3 2;
  }
  .ln.cttr {
    stroke: var(--ink);
  }
  rect.buy {
    fill: var(--up-soft);
  }
  rect.sell {
    fill: var(--down-soft);
  }
  .sw {
    display: inline-block;
    width: 10px;
    height: 2px;
    margin: 0 4px 3px 8px;
    vertical-align: middle;
    background: var(--ink);
  }
  .sw.pg {
    background: var(--ink3);
  }
  .sw.buy {
    height: 6px;
    background: var(--up-soft);
  }
  .sw.sell {
    height: 6px;
    background: var(--down-soft);
  }
  .line {
    font-size: var(--fs-13);
    margin: var(--sp-4) 0 0;
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-4) var(--sp-12);
  }
  .est {
    white-space: nowrap;
  }
  .tape {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-12);
  }
  .tape th {
    color: var(--ink3);
    font-weight: 400;
    text-align: left;
  }
  .tape tr {
    border-bottom: 1px solid var(--line);
  }
  /* 칸 사이 여백 — 수량 · 금액 · 주도가 한 덩어리로 붙어 읽히던 것(10-25). */
  .tape th,
  .tape td {
    padding: 2px 0 2px 8px;
    white-space: nowrap;
  }
  .tape th:first-child,
  .tape td:first-child {
    padding-left: 0;
  }
  .r {
    text-align: right;
  }
  .heat-wrap {
    overflow-x: auto;
  }
  .heat {
    border-collapse: separate;
    border-spacing: 1px;
    font-size: var(--fs-12);
  }
  .heat th.lv {
    padding: 0;
    text-align: center;
  }
  .heat th.grp {
    text-align: center;
  }
  .heat th {
    color: var(--ink3);
    font-weight: 400;
    padding: 0 2px;
    white-space: nowrap;
  }
  .hc {
    width: 12px;
    height: 10px;
    background: var(--s2);
  }
  .hc.pos {
    background: rgb(255 84 104 / calc(var(--a) * 0.85));
  }
  .hc.neg {
    background: rgb(74 141 255 / calc(var(--a) * 0.85));
  }
  .dim {
    color: var(--ink3);
    font-size: var(--fs-12);
  }
  .err {
    color: var(--warn);
    font-size: var(--fs-12);
  }
  .retry {
    margin-left: var(--sp-8);
  }
  @media (max-width: 760px) {
    .blocks {
      /* 1fr = minmax(auto, 1fr) 이라 호가 열지도 최소 폭(603px)까지 열이 넓어졌다 — 화면 폭에 묶는다(10-25). */
      grid-template-columns: minmax(0, 1fr);
    }
  }

  .more-t {
    min-height: 36px;
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .more-t:hover {
    color: var(--pt);
  }

  /* 폰 — 블록 한 행씩 · 시트 안 블록은 13px 이상(열지도 머리 10px → 13px, 칸도 키운다). */
  .prows {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    border-top: 1px solid var(--line);
  }

  .sb {
    display: grid;
    gap: 8px;
    padding: 0 16px 24px;
    min-width: 0;
  }

  @media (max-width: 760px) {
    .fip {
      min-height: 0;
    }

    .summary {
      gap: 6px 16px;
      font-size: 15px;
    }

    .k,
    .legend,
    .dim,
    .err {
      font-size: 13px;
    }

    .bt {
      font-size: 16px;
      color: var(--ink);
    }

    .line,
    .tape {
      font-size: 14px;
    }

    .tape th,
    .tape td {
      padding: 6px 0 6px 10px;
    }

    .chart {
      height: 120px;
    }

    .heat {
      font-size: 13px;
    }

    .hc {
      width: 18px;
      height: 16px;
    }

    .more-t {
      min-height: 44px;
    }
  }
</style>
