<script lang="ts">
  /**
   * 복기 귀인 상세 — 한 묶음(시장 × 전략 × 검출기)의 판정 · 진입 깔때기 · 미진입 사후 · 성과 · 포지션 관리(청산 사유 · MFE/MAE ·
   * 청산 효율 분포 · 청산 뒤 경로) · 거래 목록. plan/UI.md §18.1 `ui.runtime_review_attribution.v1`.
   * 값·문장은 서버 그대로다: 판정 문장·표본 게이트·bp·R 은 옮기기만 하고, 여기서 하는 일은 배치 · 단위 표기(bp → % · R) ·
   * 거래 행을 묶음에 맞춰 고르기 · 분포 칸 세기뿐이다.
   */
  import type { AttrGroup, AttrTrade } from '../../data/attribution';
  import { captureBins } from '../../data/attribution';
  import { rText, ratioText } from '../../data/valuation';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { reasonText } from '../../blank';
  import LineChart from '../../components/LineChart.svelte';
  import ScatterChart from '../../components/ScatterChart.svelte';
  import type { LineSeries, ScatterPoint } from '../../components/lineChart';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import Term from '../../widgets/Term.svelte';
  import { shareText } from './ledger';
  import { decimalDirection, moneyText } from './view';

  let { group, trades }: { group: AttrGroup; trades: readonly AttrTrade[] } = $props();

  const f = $derived(group.funnel);
  const nt = $derived(group.no_trade);
  const perf = $derived(group.performance);
  const m = $derived(group.management);
  /** 표본 게이트 미달 판정 — 서버 n/required 를 한 줄로(같은 문장 반복 대신). */
  const gated = $derived(group.verdicts.filter((v) => v.status === 'INSUFFICIENT_SAMPLE'));

  function nameOf(t: AttrTrade): string {
    return t.name ?? t.symbol ?? t.instrument_id;
  }

  function openPosition(id: string, event: Event) {
    overlays.open('drawer', { type: 'runtimePosition', id }, { returnFocus: event.currentTarget as HTMLElement });
  }

  /** 깔때기 막대 — 후보 수 대비 너비(표시 비율, 값은 서버 건수). */
  const stages = $derived([
    { id: 'c', label: '후보', count: f.candidates, rate: null as number | null },
    { id: 's', label: '시나리오 성립', count: f.scenario_ready, rate: f.conversion.scenario_bp },
    { id: 't', label: '트리거', count: f.triggered, rate: f.conversion.trigger_bp },
    { id: 'f', label: '체결', count: f.filled, rate: f.conversion.fill_bp },
  ]);
  const widest = $derived(Math.max(1, f.candidates));

  const scatter = $derived<ScatterPoint[]>(
    trades
      .filter((t) => t.path_metrics.unit === 'R' && t.path_metrics.mfe_bp !== null && t.path_metrics.mae_bp !== null)
      .map((t) => ({
        id: t.position_id,
        x: (t.path_metrics.mae_bp ?? 0) / 10_000,
        y: (t.path_metrics.mfe_bp ?? 0) / 10_000,
        tone: t.net_r_bp === null ? 'muted' : t.net_r_bp > 0 ? 'up' : t.net_r_bp < 0 ? 'down' : 'muted',
        title: `${nameOf(t)} · ${t.exit_date ?? `청산일 — ${reasonText(t.blank_reason)}`}`,
        lines: [
          `순 R ${rText(t.net_r_bp) ?? '—'} · 청산 효율 ${t.path_metrics.capture_bp === null ? '—' : shareText(t.path_metrics.capture_bp)}`,
          `청산 사유 ${say('exitClass', t.exit_class, t.exit_class)}`,
        ],
      })),
  );

  const bins = $derived(captureBins(trades.filter((t) => t.path_metrics.unit === 'R')));
  const binMax = $derived(Math.max(1, ...bins.map((b) => b.count)));

  type After = 'stop' | 'take' | 'time';
  const AFTER: Record<After, readonly string[]> = {
    stop: ['INITIAL_STOP', 'PROTECTION_FALLBACK'],
    take: ['TAKE_PROFIT_1', 'TAKE_PROFIT_2', 'TRAIL_STOP', 'GIVEBACK'],
    time: ['TIME_STOP', 'HOLDING_LIMIT'],
  };
  let after = $state<After>('stop');
  const SERIES_CAP = 12;
  const paths = $derived.by<LineSeries[]>(() => {
    const out: LineSeries[] = [];
    for (const t of trades) {
      t.exits.forEach((e, k) => {
        if (!AFTER[after].includes(e.class) || e.post === null || e.post.unit !== 'R' || e.post.path_bp.length === 0) return;
        out.push({
          id: `${t.position_id}#${k}`,
          label: `${nameOf(t)} ${say('exitClass', e.class, '')}`,
          tone: e.post.close_bp !== null && e.post.close_bp > 0 ? 'up' : 'down',
          points: e.post.path_bp.map((v, i) => ({ x: `D+${String(i + 1).padStart(2, '0')}`, y: v / 10_000 })),
        });
      });
    }
    return out.slice(0, SERIES_CAP);
  });
  const afterCount = $derived(trades.reduce((n, t) => n + t.exits.filter((e) => AFTER[after].includes(e.class) && e.post?.unit === 'R').length, 0));

  function rAxis(v: number): string {
    return `${v > 0 ? '+' : ''}${v.toFixed(v !== 0 && Math.abs(v) < 1 ? 1 : 0)}R`;
  }

  /** 툴팁 값 — 서버 bp 를 R 로 되돌린 수를 둘째 자리까지(rText 규칙). */
  function rValue(v: number): string {
    return rText(Math.round(v * 10_000)) ?? '—';
  }

  function stamp(iso: string | null): string {
    return iso ? kstStamp(iso, now.minute) : '—';
  }
</script>

<div class="detail">
  <!-- 판정 -->
  <section class="blk">
    <h3>판정 <span class="dim">— 판정표 {group.verdicts[0]?.rule ?? ''} · 표본 게이트를 넘을 때만 결론</span></h3>
    <ul class="verdicts">
      {#each group.verdicts.filter((v) => v.status !== 'INSUFFICIENT_SAMPLE') as v (v.code)}
        <li class="v st-{v.status} sev-{v.severity}">
          <span class="badge"><Term domain="verdictStatus" code={v.status} /></span>
          <span class="vt">{v.text}</span>
        </li>
      {/each}
      {#if gated.length}
        <li class="v st-INSUFFICIENT_SAMPLE">
          <span class="badge"><Term domain="verdictStatus" code="INSUFFICIENT_SAMPLE" /></span>
          <span class="vt">{#each gated as v, i (v.code)}{#if i} · {/if}<Term domain="verdict" code={v.code} /> <span class="tnum">{v.n}/{v.required}</span>{/each}</span>
        </li>
      {/if}
    </ul>
  </section>

  <div class="two">
    <!-- 진입 깔때기 -->
    <section class="blk">
      <h3>진입 깔때기 <span class="dim">— 후보 → 시나리오 → 트리거 → 체결</span></h3>
      <ol class="funnel">
        {#each stages as s (s.id)}
          <li>
            <span class="fl">{s.label}</span>
            <span class="bar" aria-hidden="true"><span style:width="{(s.count / widest) * 100}%"></span></span>
            <span class="fv tnum">{s.count}{#if s.rate !== null}<span class="dim"> · {shareText(s.rate)}</span>{/if}</span>
          </li>
        {/each}
      </ol>
      {#if f.drops.length}
        <ul class="drops">
          {#each f.drops as d (d.stage + d.reason)}
            <li><Term domain="reviewStage" code={d.stage} /> · <Term domain="funnelDrop" code={d.reason} /><span class="tnum">{d.count}</span></li>
          {/each}
        </ul>
      {/if}
    </section>

    <!-- 미진입 사후 -->
    <section class="blk">
      <h3>미진입 사후 <span class="dim">— 10거래일 · 수수료 전</span></h3>
      <dl class="kv">
        <div><dt>놓친 기회</dt><dd class="tnum dir-up">{nt.missed.n}건 · {rText(nt.missed.r_sum_bp) ?? '—'}</dd></div>
        <div><dt>피한 손실</dt><dd class="tnum dir-down">{nt.avoided.n}건 · {rText(nt.avoided.r_sum_bp) ?? '—'}</dd></div>
        <div><dt>진입가 미도달</dt><dd class="tnum">{nt.not_filled}건</dd></div>
        <div><dt>라벨 대기</dt><dd class="tnum">{nt.pending}건 / 기록 {nt.records}</dd></div>
      </dl>
      {#if nt.by_reason.some((r) => r.count > 0)}
        <ul class="drops">
          {#each nt.by_reason.filter((r) => r.count > 0) as r (r.reason)}
            <li><Term domain="noTrade" code={r.reason} /><span class="tnum">{r.count}</span></li>
          {/each}
        </ul>
      {/if}
    </section>
  </div>

  <!-- 성과 -->
  <section class="blk">
    <h3>성과 <span class="dim">— 순손익 = 수수료·세금 차감 실현 · 전략 청산 {perf.eligible}/{perf.closed}</span></h3>
    <dl class="kv wide">
      <div><dt>승률</dt><dd class="tnum">{perf.win_rate_bp === null ? '—' : shareText(perf.win_rate_bp)} <span class="dim">{perf.wins}승 {perf.losses}패{perf.breakeven ? ` ${perf.breakeven}무` : ''}</span></dd></div>
      {#if perf.r}
        <div><dt>순 R 평균 · 중앙</dt><dd class="tnum">{rText(perf.r.mean_bp) ?? '—'} · {rText(perf.r.median_bp) ?? '—'} <span class="dim">n {perf.r.n}</span></dd></div>
        <div><dt>평균 이익 · 손실</dt><dd class="tnum">{rText(perf.r.avg_win_bp) ?? '—'} · {rText(perf.r.avg_loss_bp) ?? '—'}</dd></div>
        <div><dt>PF(R)</dt><dd class="tnum" use:tip={perf.r.profit_factor_blank_reason}>{ratioText(perf.r.profit_factor_bp) ?? '—'}</dd></div>
        <div><dt>최대 낙폭(누적 R)</dt><dd class="tnum">{perf.r.max_drawdown_bp === null ? '—' : rText(-perf.r.max_drawdown_bp)}</dd></div>
      {:else}
        <div class="full"><dt>순 R</dt><dd class="dim">{perf.r_blank_reason ?? '—'}</dd></div>
      {/if}
      <div><dt>보유(세션) 중앙 · 최대</dt><dd class="tnum">{perf.holding.median_sessions ?? '—'} · {perf.holding.max_sessions ?? '—'} <span class="dim">n {perf.holding.n}</span></dd></div>
      {#each perf.money as mo (mo.currency)}
        <div><dt>순손익 {mo.currency === 'KRW' ? '원' : mo.currency}</dt><dd class="tnum dir-{decimalDirection(mo.net)}">{moneyText(mo.net, mo.currency)}</dd></div>
        <div><dt>수수료·세금 · 수수료 전</dt><dd class="tnum">{moneyText(mo.fees, mo.currency)} · {moneyText(mo.gross_before_fees, mo.currency)}</dd></div>
        <div><dt>PF(금액) · 최대 낙폭</dt><dd class="tnum"><span use:tip={mo.profit_factor_blank_reason}>{ratioText(mo.profit_factor_bp) ?? '—'}</span> · {moneyText(mo.max_drawdown, mo.currency)}</dd></div>
      {/each}
    </dl>
  </section>

  <!-- 포지션 관리 -->
  <section class="blk">
    <h3>포지션 관리 <span class="dim">— 완료 일봉 기준 · 청산 뒤 {m.horizon_sessions}세션</span></h3>
    {#if m.exits.length}
      <div class="rows exits" role="table" aria-label="청산 사유별">
        <div class="r head" role="row"><span role="columnheader">청산 사유</span><span role="columnheader" class="num">매도</span><span role="columnheader" class="num">마지막 청산</span><span role="columnheader" class="num">순 R 평균 · 중앙</span></div>
        {#each m.exits as e (e.class)}
          <div class="r" role="row">
            <span role="cell"><Term domain="exitClass" code={e.class} /></span>
            <span role="cell" class="num tnum">{e.exits}</span>
            <span role="cell" class="num tnum">{e.lots_closed}</span>
            <span role="cell" class="num tnum">{e.net_r.n ? `${rText(e.net_r.mean_bp)} · ${rText(e.net_r.median_bp)} (${e.net_r.n})` : '—'}</span>
          </div>
        {/each}
      </div>
    {:else}
      <p class="dim">청산된 거래 없음</p>
    {/if}
    <dl class="kv wide">
      <div><dt>MFE 중앙(사분위)</dt><dd class="tnum">{rText(m.mfe.median_bp) ?? '—'} <span class="dim">({rText(m.mfe.p25_bp) ?? '—'} ~ {rText(m.mfe.p75_bp) ?? '—'}) n {m.mfe.n}</span></dd></div>
      <div><dt>MAE 중앙(사분위)</dt><dd class="tnum">{rText(m.mae.median_bp) ?? '—'} <span class="dim">({rText(m.mae.p25_bp) ?? '—'} ~ {rText(m.mae.p75_bp) ?? '—'}) n {m.mae.n}</span></dd></div>
      <div><dt>청산 효율 중앙</dt><dd class="tnum">{m.capture.median_bp === null ? '—' : shareText(m.capture.median_bp)} <span class="dim">n {m.capture.n} · MFE 1R 이상 {m.capture.room_1r.median_bp === null ? '—' : shareText(m.capture.room_1r.median_bp)} (n {m.capture.room_1r.n})</span></dd></div>
      <div><dt>손절 뒤 진입가 회복</dt><dd class="tnum">{m.after_stop.rate_bp === null ? '—' : shareText(m.after_stop.rate_bp)} <span class="dim">{m.after_stop.reclaimed}/{m.after_stop.complete} · 대기 {m.after_stop.pending}</span></dd></div>
      <div><dt>익절 뒤 추가 상승 중앙</dt><dd class="tnum">{rText(m.after_take.median_further_bp) ?? '—'} <span class="dim">n {m.after_take.complete} · 대기 {m.after_take.pending}</span></dd></div>
      <div><dt>시간 청산 뒤 종가 중앙</dt><dd class="tnum">{rText(m.after_time.median_close_bp) ?? '—'} <span class="dim">오름 {m.after_time.up} · 내림 {m.after_time.down} · 대기 {m.after_time.pending}</span></dd></div>
    </dl>
    {#if m.alternative_exits.length}
      <div class="rows exits" role="table" aria-label="다른 청산 규칙이었다면">
        <div class="r head" role="row">
          <span role="columnheader">다른 청산 규칙이었다면 <span class="dim">(쓰지 않은 규칙 · 일봉 종가 · 수수료 전)</span></span>
          <span role="columnheader" class="num">발동/거래</span>
          <span role="columnheader" class="num">나음 · 나쁨</span>
          <span role="columnheader" class="num">실제 대비 R 중앙 · 평균</span>
        </div>
        {#each m.alternative_exits as a (a.rule)}
          <div class="r" role="row">
            <span role="cell"><Term domain="altExitRule" code={a.rule} /></span>
            <span role="cell" class="num tnum">{a.fired}/{a.lots}</span>
            <span role="cell" class="num tnum">{a.better} · {a.worse}</span>
            <span role="cell" class="num tnum">{a.median_vs_actual_bp === null ? '—' : `${rText(a.median_vs_actual_bp)} · ${rText(a.mean_vs_actual_bp)}`}</span>
          </div>
        {/each}
      </div>
    {/if}

    <div class="charts">
      <figure>
        <figcaption>MFE · MAE <span class="dim">(거래 하나 = 점 · 빨강 이익 · 파랑 손실)</span></figcaption>
        <ScatterChart
          points={scatter}
          xLabel="MAE(최대 불리)"
          yLabel="MFE(최대 유리)"
          xFormat={rValue}
          yFormat={rValue}
          xTickFormat={rAxis}
          yTickFormat={rAxis}
          label="거래별 최대 유리·불리 이동(R)"
          empty="R 로 잴 수 있는 청산 거래 없음"
          onpick={(id) => overlays.open('drawer', { type: 'runtimePosition', id })}
        />
      </figure>
      <figure>
        <figcaption>청산 효율 분포 <span class="dim">(실현 ÷ MFE)</span></figcaption>
        <ul class="hist" aria-label="청산 효율 분포">
          {#each bins as b (b.id)}
            <li><span class="hl">{b.label}</span><span class="bar" aria-hidden="true"><span style:width="{(b.count / binMax) * 100}%"></span></span><span class="tnum hv">{b.count}</span></li>
          {/each}
        </ul>
      </figure>
    </div>

    <figure class="after">
      <figcaption>
        <span>청산 뒤 경로 <span class="dim">(청산가 대비 · {afterCount}건 중 최근 {Math.min(afterCount, SERIES_CAP)})</span></span>
        <Segmented
          label="청산 종류"
          options={[
            { id: 'stop', label: '손절 뒤' },
            { id: 'take', label: '익절 뒤' },
            { id: 'time', label: '시간 청산 뒤' },
          ]}
          value={after}
          onchange={(id) => (after = id)}
        />
      </figcaption>
      <LineChart series={paths} yFormat={(v) => rText(Math.round(v * 10_000)) ?? '—'} yTickFormat={rAxis} baseline={0} deltaLabel="" label="청산 뒤 세션별 종가(청산가 대비 R)" empty="청산 뒤 경로 없음" />
    </figure>
  </section>

  <!-- 거래 목록 -->
  <section class="blk">
    <h3>거래 <span class="dim">— {trades.length}건 · 최근 청산 순</span></h3>
    {#if trades.length === 0}
      <p class="dim">이 기간에 청산된 거래 없음</p>
    {:else}
      <div class="rows trades" role="table" aria-label="거래 목록">
        <div class="r head" role="row">
          <span role="columnheader">종목</span><span role="columnheader">청산</span><span role="columnheader" class="num">보유</span><span role="columnheader" class="num">순 R</span><span role="columnheader" class="num">MFE · MAE</span><span role="columnheader" class="num">효율</span><span role="columnheader">청산 사유</span><span role="columnheader" class="num">실현 손익</span>
        </div>
        {#each trades as t (t.position_id)}
          <div class="r" role="row">
            <span role="cell" class="nmc"><button type="button" class="link nm" onclick={(e) => openPosition(t.position_id, e)} use:tip={t.blank_reason}>{nameOf(t)}</button>{#if t.symbol}<span class="code mono">{t.symbol}</span>{/if}</span>
            <span role="cell" class="tnum" data-k="청산">{stamp(t.closed_at)}</span>
            <span role="cell" class="num tnum" data-k="보유">{t.holding_sessions ?? '—'}세션</span>
            <span role="cell" class="num tnum dir-{t.net_r_bp === null ? 'flat' : t.net_r_bp > 0 ? 'up' : t.net_r_bp < 0 ? 'down' : 'flat'}" data-k="순 R">{rText(t.net_r_bp) ?? '—'}</span>
            <span role="cell" class="num tnum" data-k="MFE·MAE" use:tip={t.path_metrics.blank_reason}>{t.path_metrics.unit === 'R' ? `${rText(t.path_metrics.mfe_bp) ?? '—'} · ${rText(t.path_metrics.mae_bp) ?? '—'}` : `${shareText(t.path_metrics.mfe_bp)} · ${shareText(t.path_metrics.mae_bp)}`}</span>
            <span role="cell" class="num tnum" data-k="효율">{t.path_metrics.capture_bp === null ? '—' : shareText(t.path_metrics.capture_bp)}</span>
            <span role="cell" data-k="청산 사유"><Term domain="exitClass" code={t.exit_class} />{#if t.exits.length > 1}<span class="dim"> · 매도 {t.exits.length}회</span>{/if}</span>
            <span role="cell" class="num tnum dir-{decimalDirection(t.realized_pnl)}" data-k="실현">{moneyText(t.realized_pnl, t.currency)}</span>
          </div>
        {/each}
      </div>
    {/if}
  </section>
</div>

<style>
  .detail {
    display: grid;
    gap: var(--sp-24);
    min-width: 0;
  }

  .blk {
    min-width: 0;
  }

  .two {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: var(--sp-24);
  }

  h3 {
    margin: 0 0 8px;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  h3 .dim {
    font-weight: 400;
  }

  .dim {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .verdicts {
    display: grid;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-13);
  }

  .v {
    display: grid;
    grid-template-columns: 5.5em minmax(0, 1fr);
    gap: 8px;
    align-items: baseline;
    color: var(--ink3);
  }

  .v .vt {
    overflow-wrap: anywhere;
  }

  .v .badge {
    font-size: var(--fs-12);
  }

  .v.st-FIRED {
    color: var(--ink);
  }

  .v.st-FIRED.sev-WARN .badge {
    color: var(--ink);
    font-weight: 600;
  }

  .v.st-NOT_FIRED {
    color: var(--ink2);
  }

  .funnel {
    display: grid;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-13);
  }

  .funnel li,
  .hist li {
    display: grid;
    grid-template-columns: 7em minmax(0, 1fr) 7.5em;
    gap: 8px;
    align-items: center;
  }

  .bar {
    display: block;
    height: 8px;
    background: var(--line);
    border-radius: 2px;
    overflow: hidden;
  }

  .bar > span {
    display: block;
    height: 100%;
    background: var(--ink2);
  }

  .fv,
  .hv {
    text-align: right;
  }

  .drops {
    display: grid;
    gap: 2px;
    margin: 10px 0 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .drops li {
    display: flex;
    justify-content: space-between;
    gap: 8px;
  }

  .kv {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 6px 16px;
    margin: 0;
    font-size: var(--fs-13);
  }

  .kv.wide {
    grid-template-columns: repeat(auto-fill, minmax(15em, 1fr));
    margin-top: 10px;
  }

  .kv div {
    min-width: 0;
  }

  .kv .full {
    grid-column: 1 / -1;
  }

  .kv dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .kv dd {
    margin: 0;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .rows {
    display: grid;
    font-size: var(--fs-13);
  }

  .rows .r {
    display: grid;
    gap: 4px 10px;
    padding: 7px 0;
    border-top: 1px solid var(--line);
    align-items: baseline;
  }

  .rows .r.head {
    border-top: 0;
    padding-top: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .exits .r {
    grid-template-columns: minmax(0, 1.4fr) 4em 6em minmax(0, 1.4fr);
  }

  .trades .r {
    grid-template-columns: minmax(0, 1.6fr) 8em 4.5em 5.5em 9.5em 4.5em minmax(0, 1.2fr) 8em;
  }

  .num {
    text-align: right;
  }

  .nm {
    font-weight: 500;
  }

  .nmc {
    overflow-wrap: anywhere;
  }

  .code {
    margin-left: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .link {
    padding: 0;
    background: none;
    border: 0;
    color: var(--ink);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .link:hover {
    text-decoration: underline;
  }

  .charts {
    display: grid;
    grid-template-columns: minmax(0, 3fr) minmax(0, 2fr);
    gap: var(--sp-24);
    margin-top: 16px;
  }

  figure {
    margin: 0;
    min-width: 0;
  }

  figcaption {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: center;
    gap: 6px 12px;
    margin-bottom: 6px;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .after {
    margin-top: 16px;
  }

  .hist {
    display: grid;
    gap: 6px;
    margin: 8px 0 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .hist li {
    grid-template-columns: 6.5em minmax(0, 1fr) 2.5em;
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  @media (max-width: 900px) {
    .two,
    .charts {
      grid-template-columns: minmax(0, 1fr);
    }

    .trades .r.head {
      display: none;
    }

    /* 폰 — 한 거래 = 두 줄 카드(가로 넘침 없음): 종목·실현 → 나머지는 이름표 붙은 칸. */
    .trades .r {
      grid-template-columns: minmax(0, 1fr) auto;
    }

    .trades .r > span:not(.nmc) {
      text-align: left;
      font-size: var(--fs-12);
      color: var(--ink2);
    }

    .trades .r > span[data-k]::before {
      content: attr(data-k) ' ';
      color: var(--ink3);
    }

    .exits .r {
      grid-template-columns: minmax(0, 1fr) 3em 4.5em;
    }

    .exits .r > span:last-child {
      grid-column: 1 / -1;
      text-align: left;
    }
  }
</style>
