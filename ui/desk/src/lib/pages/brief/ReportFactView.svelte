<script lang="ts">
  /**
   * 세션 리포트 사실 한 개의 목적형 표현(2026-09-27 대표님 "정보를 무지성으로 때려박는다 · api 값이 그대로 노출된다").
   * - 시장 폭 = 보드(KOSPI · KOSDAQ)별 상승·보합·하락 막대 + 신고가·신저가 + 이평선 위 비율 + 국면 라벨, 아래 코스피 상승·하락 종목 수
   *   추세(lake 일별 계열, 리포트 날짜까지). 측정 계약·원천·기준일 같은 메타는 작은 "출처" 표지의 툴팁.
   * - 실시간 지수 = 이름 · 현재값 · 등락만. 섹터 = RS 막대. 수급 = 보드 표. 시나리오·관심종목 변동 = 시각(KST) · 종목 이름 · 전이 · 사유(화면 말),
   *   식별자·개정 해시는 행 툴팁에만.
   * 모양이 기대와 다르면 구조 렌더러(ValueView)로 원문을 보인다 — 숨기지 않는다. 값·판정은 만들지 않는다.
   */
  import LineChart from '../../components/LineChart.svelte';
  import { NO_REASON } from '../../blank';
  import { desk, lookupSymbol } from '../../data/client.svelte';
  import { REPORT_KEY_LABELS, say } from '../../glossary';
  import { direction, level, pct, signed } from '../../format';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Mark from '../../widgets/state/Mark.svelte';
  import {
    boardRegimes,
    breadthBoards,
    breadthProvenance,
    breadthTrend,
    dayShort,
    flowRows,
    kstShort,
    liveIndices,
    reasonText,
    scenarioChanges,
    sectorRows,
    unsupportedAxes,
    watchChanges,
  } from './reportFacts';
  import ValueView from './ValueView.svelte';

  let { section, label, value, reportDate }: { section: string; label: string; value: unknown; reportDate: string } = $props();

  const kind = $derived(`${section}/${label}`);
  const list = $derived(Array.isArray(value) ? value : []);

  const breadth = $derived(kind === 'breadth/market_context' ? breadthBoards(value) : null);
  const regimes = $derived(kind === 'breadth/market_context' ? boardRegimes(value) : []);
  const prov = $derived(kind === 'breadth/market_context' ? breadthProvenance(value, now.minute) : null);
  const axes = $derived(kind === 'breadth/market_context' ? unsupportedAxes(value) : []);
  const trend = $derived(kind === 'breadth/market_context' ? breadthTrend(desk.marketContext.env?.data.markets.KR.series, reportDate) : null);
  const indices = $derived(kind === 'breadth/live_indices' ? liveIndices(value) : null);
  const sectors = $derived(kind === 'sectors/sector_rs' ? sectorRows(value) : null);
  const flows = $derived(kind === 'flows/market_flows' ? flowRows(value) : null);
  const scen = $derived(kind === 'scenario_changes/scenario_transition_events' ? scenarioChanges(list) : null);
  const watch = $derived(kind === 'watchlist_changes/watchlist_transition_events' ? watchChanges(list) : null);

  // 종목 이름 — 사전 조회(워커). 모르면 코드 그대로.
  let names = $state.raw<ReadonlyMap<string, string>>(new Map());
  $effect(() => {
    const rows = scen ?? watch;
    if (!rows) return;
    const want = [...new Set(rows.map((r) => r.symbol).filter((s): s is string => s !== null && !names.has(s)))].slice(0, 200);
    let live = true;
    for (const code of want) {
      lookupSymbol('KR', code).then((found) => {
        if (!live) return;
        const name = found.ref?.name_ko ?? found.ref?.name ?? null;
        if (name) names = new Map(names).set(code, name);
      });
    }
    return () => {
      live = false;
    };
  });
  const nameOf = (code: string | null) => (code === null ? '—' : (names.get(code) ?? code));

  const signedPct = (v: number | null, digits = 2) => (v === null ? '—' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(digits)}%`);
  const plainPct = (v: number | null) => (v === null ? '—' : `${v.toFixed(1)}%`);
  const count = (v: number | null) => (v === null ? '—' : v.toLocaleString('ko-KR'));
  const z = (v: number | null) => (v === null ? '—' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(2)}`);

  /** 막대 칸 비율 — 받은 수의 몫(표시 전용). */
  function share(part: number | null, total: number): string {
    return part === null || total <= 0 ? '0%' : `${((part / total) * 100).toFixed(2)}%`;
  }

  const sectorMax = $derived(sectors ? Math.max(1e-9, ...sectors.map((r) => Math.abs(r.rs ?? 0))) : 1);
</script>

{#if breadth !== null && breadth.length > 0}
  <div class="breadth">
    <div class="boards">
      {#each breadth as b (b.board)}
        {@const total = b.advances + b.declines + (b.unchanged ?? 0)}
        {@const reg = regimes.find((r) => r.board === b.board) ?? null}
        <div class="board">
          <p class="bh">
            <b>{b.board}</b>
            {#if b.session}<span class="dim tnum">{dayShort(b.session)} 기준</span>{/if}
            {#if b.blankReasons.length}<Mark label="{b.board} 시장 폭" reason={b.blankReasons.join(' · ')} />{/if}
          </p>
          <div class="adbar" role="img" aria-label="상승 {b.advances} · 보합 {b.unchanged ?? (b.blankReasons.length ? b.blankReasons.join(' · ') : NO_REASON)} · 하락 {b.declines}">
            <span class="up" style:width={share(b.advances, total)}></span>
            {#if b.unchanged !== null}<span class="flat" style:width={share(b.unchanged, total)}></span>{/if}
            <span class="down" style:width={share(b.declines, total)}></span>
          </div>
          <p class="adn tnum">
            <span class="dir-up">상승 {count(b.advances)}</span>
            {#if b.unchanged !== null}<span class="dim">보합 {count(b.unchanged)}</span>{/if}
            <span class="dir-down">하락 {count(b.declines)}</span>
          </p>
          <dl class="kv">
            <div>
              <dt>순상승 비율</dt>
              <dd class="tnum dir-{direction(b.netAdvancePct)}">{signedPct(b.netAdvancePct, 1)}{#if b.netAdvancePctMa !== null}<span class="dim"> · {b.smoothing ?? ''}일 평균 {signedPct(b.netAdvancePctMa, 1)}</span>{/if}</dd>
            </div>
            <div>
              <dt>신고가 · 신저가</dt>
              <dd class="tnum"><span class="dir-up">{count(b.newHighs)}</span> · <span class="dir-down">{count(b.newLows)}</span>{#if b.highLowWindow !== null}<span class="dim"> ({b.highLowWindow}거래일)</span>{/if}</dd>
            </div>
            <div>
              <dt>이평선 위 종목</dt>
              <dd class="tnum">20일 {plainPct(b.aboveMa20)} · 50일 {plainPct(b.aboveMa50)} · 200일 {plainPct(b.aboveMa200)}</dd>
            </div>
            {#if reg}
              <div>
                <dt>국면</dt>
                <dd>
                  {say('regime', reg.posture, '자세 없음')}{#if reg.breadthState} · {say('regime', reg.breadthState)}{/if}
                  <span class="dim">· 추세 {say('regime', reg.trend)} · 변동성 {say('regime', reg.volatility)}{#if reg.flowState} · 수급 {say('regime', reg.flowState)}{/if}</span>
                </dd>
              </div>
              <div>
                <dt>지수</dt>
                <dd class="tnum">
                  20일 <span class="dir-{direction(reg.ret20)}">{signedPct(reg.ret20, 1)}</span> · 60일 고점 대비 {signedPct(reg.ddFromHigh60, 1)} · 200일선 {signedPct(reg.ma200Dist, 1)}
                  <span class="dim">· ADX {reg.adx === null ? '—' : reg.adx.toFixed(0)} · ATR {plainPct(reg.atrPct)}{#if reg.atrPercentile !== null} (백분위 {reg.atrPercentile.toFixed(0)}){/if}</span>
                </dd>
              </div>
            {/if}
          </dl>
        </div>
      {/each}
    </div>
    {#if trend}
      <div class="trend">
        <p class="sub">코스피 상승·하락 종목 수 <span class="dim">— 거래일 종가(KRX) · {trend[0].points.length}거래일</span></p>
        <LineChart series={trend} height={150} xFormat={dayShort} yFormat={(v) => `${v.toLocaleString('ko-KR')}종목`} yTickFormat={(v) => v.toLocaleString('ko-KR')} label="코스피 상승·하락 종목 수 추이" />
      </div>
    {/if}
    <p class="foot">
      {#if prov}<Mark tone="muted" text="출처" label="시장 폭 출처" reason={prov.line || '출처 메타 없음'} />{/if}
      {#if prov?.stale}<Mark text="기준일 다름" label="시장 폭 기준일" reason={prov.stale} />{/if}
      {#each axes as [axis, why] (axis)}<Mark tone="muted" text="{say('reportKey', axis, axis)} 미지원" label={say('reportKey', axis, axis)} reason={why} />{/each}
    </p>
  </div>
{:else if indices !== null}
  <div class="indices">
    {#each indices.rows as r (r.raw)}
      <p class="ix" use:tip={r.raw}>
        <span class="nm">{r.name}</span>
        <b class="tnum">{r.current === null ? '—' : level(r.current)}</b>
        <span class="tnum dir-{direction(r.change)}">{r.change === null ? '—' : signed(r.change)} · {r.changePct === null ? '—' : pct(r.changePct)}</span>
        {#if r.suspect}<Mark tone="crit" label="{r.name} 값 의심" reason={r.suspect} />{/if}
        {#if r.note}<Mark tone="muted" label="{r.name} 타당성 메모" reason={r.note} />{/if}
      </p>
    {/each}
    <p class="foot">
      {#if indices.fetchedAt}<span class="dim tnum">{kstShort(indices.fetchedAt, now.minute)} 수신</span>{/if}
      {#if indices.source}<Mark tone="muted" text="출처" label="지수 출처" reason={say('source', indices.source, indices.source)} />{/if}
      {#if indices.blank}<Mark label="실시간 지수" reason={indices.blank} />{/if}
    </p>
  </div>
{:else if sectors !== null}
  {@const market = sectors.find((r) => r.market !== null)?.market ?? null}
  <div class="sectors">
    {#if market !== null}<p class="sub">시장 수익률 <span class="tnum dir-{direction(market)}">{signedPct(market)}</span> <span class="dim">— RS = 섹터 시총가중 수익률 − 시장</span></p>{/if}
    <ol class="rs">
      {#each sectors as r (r.sector)}
        <li use:tip={`시총가중 ${signedPct(r.ret)} · 구성 ${count(r.members)}종목${r.leading ? ' · 선도' : ''}${r.lagging ? ' · 부진' : ''}`}>
          <span class="rk tnum">{r.rank ?? '—'}</span>
          <span class="sn">{r.sector}{#if r.leading}<span class="tag">선도</span>{/if}{#if r.lagging}<span class="tag">부진</span>{/if}</span>
          <span class="track" aria-hidden="true">
            {#if r.rs !== null}<span class="bar {r.rs >= 0 ? 'pos' : 'neg'}" style:width="{(Math.abs(r.rs) / sectorMax) * 50}%"></span>{/if}
          </span>
          <span class="rv tnum dir-{direction(r.rs)}">{signedPct(r.rs)}</span>
        </li>
      {/each}
    </ol>
  </div>
{:else if flows !== null}
  <table class="tbl">
    <thead><tr><th>보드</th><th class="num">외국인 강도</th><th class="num">기관 강도</th><th class="num">외국인 5일</th><th class="num">외국인 20일</th><th>상태</th></tr></thead>
    <tbody>
      {#each flows as f (f.board)}
        <tr>
          <td>{f.board}</td>
          <td class="num tnum dir-{direction(f.foreignZ)}">{z(f.foreignZ)}</td>
          <td class="num tnum dir-{direction(f.instZ)}">{z(f.instZ)}</td>
          <td class="num tnum dir-{direction(f.cum5)}">{count(f.cum5)}</td>
          <td class="num tnum dir-{direction(f.cum20)}">{count(f.cum20)}</td>
          <td>{say('flowState', f.state, f.state ?? '—')}</td>
        </tr>
      {/each}
    </tbody>
  </table>
  <p class="foot">
    <span class="dim">강도 = 20일 z · 누적 = 순매수 합</span>
    <Mark tone="muted" text="단위 미확인" label="누적 단위" reason="생산자가 누적 값의 단위(원·주·백만원)를 이 리포트에 적지 않았다 — 숫자 그대로" />
    {#if flows[0]?.asof}<span class="dim tnum">{dayShort(flows[0].asof)} 기준</span>{/if}
    {#if flows[0]?.source}<Mark tone="muted" text="출처" label="수급 출처" reason={say('source', flows[0].source, flows[0].source)} />{/if}
  </p>
{:else if scen !== null}
  <ul class="changes">
    {#each scen as c, i (i)}
      <li use:tip={c.ids || null}>
        <span class="t tnum">{c.at ? (kstShort(c.at, now.minute) ?? '—') : '—'}</span>
        <span class="nm">{nameOf(c.symbol)}</span>
        <span class="tr">{c.from ? say('lane', c.from) : '신규'} → <b>{say('lane', c.to)}</b></span>
        <span class="why">{reasonText(c.reason)}</span>
      </li>
    {/each}
  </ul>
{:else if watch !== null}
  <ul class="changes">
    {#each watch as c, i (i)}
      <li use:tip={c.ids || null}>
        <span class="t tnum">{c.date ? dayShort(c.date) : '—'}</span>
        <span class="nm">{nameOf(c.symbol)}</span>
        <span class="tr"><b class:dir-up={c.event === 'REGISTERED'} class:dim={c.event === 'REMOVED'}>{say('value', c.event, c.event ?? '—')}</b>{#if c.strategy}<span class="dim">{" · "}{say("strategy", c.strategy)}</span>{/if}</span>
        <span class="why">{reasonText(c.reason)}</span>
      </li>
    {/each}
  </ul>
{:else if (Array.isArray(value) && value.length === 0) || (typeof value === 'object' && value !== null && Object.keys(value).length === 0)}
  <p class="dim">없음</p>
{:else}
  <ValueView {value} labels={REPORT_KEY_LABELS} />
{/if}

<style>
  .breadth,
  .indices,
  .sectors {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 12px;
    min-width: 0;
  }

  .boards {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
    gap: 16px 32px;
  }

  .board {
    display: grid;
    gap: 6px;
    align-content: start;
    min-width: 0;
  }

  .bh {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: var(--fs-14);
  }

  .bh b {
    font-weight: 600;
    color: var(--ink);
  }

  .adbar {
    display: flex;
    height: 8px;
    border-radius: 2px;
    overflow: hidden;
    background: var(--s2);
  }

  .adbar .up {
    background: var(--up);
  }

  .adbar .flat {
    background: var(--ink3);
    opacity: 0.5;
  }

  .adbar .down {
    background: var(--down);
  }

  .adn {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
    font-size: var(--fs-14);
  }

  .kv {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    gap: 4px 12px;
    margin: 4px 0 0;
    font-size: var(--fs-13);
  }

  .kv > div {
    display: contents;
  }

  .kv dt {
    color: var(--ink3);
  }

  .kv dd {
    margin: 0;
    min-width: 0;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .trend {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 6px;
  }

  .sub {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .foot {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 12px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .ix {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 14px;
    font-size: var(--fs-14);
  }

  .ix .nm {
    min-width: 88px;
    color: var(--ink2);
  }

  .ix b {
    font-weight: 600;
    color: var(--ink);
  }

  .rs {
    display: grid;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .rs li {
    display: grid;
    grid-template-columns: 22px minmax(88px, 150px) minmax(0, 1fr) 64px;
    align-items: center;
    gap: 8px;
    min-height: 22px;
    font-size: var(--fs-13);
  }

  .rk {
    color: var(--ink3);
    text-align: right;
  }

  .sn {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .tag {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .track {
    position: relative;
    height: 8px;
  }

  .track::before {
    content: '';
    position: absolute;
    left: 50%;
    top: -3px;
    bottom: -3px;
    width: 1px;
    background: var(--line2);
  }

  .bar {
    position: absolute;
    top: 0;
    height: 8px;
    border-radius: 1px;
  }

  .bar.pos {
    left: 50%;
    background: var(--up);
  }

  .bar.neg {
    right: 50%;
    background: var(--down);
  }

  .rv {
    text-align: right;
  }

  .tbl {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-13);
  }

  .tbl th {
    padding: 0 8px 6px 0;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    text-align: left;
  }

  .tbl td {
    padding: 6px 8px 6px 0;
    border-top: 1px solid var(--line);
  }

  .tbl .num {
    text-align: right;
  }

  .changes {
    display: grid;
    gap: 0;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-13);
  }

  .changes li {
    display: grid;
    grid-template-columns: 88px minmax(80px, 150px) minmax(110px, 170px) minmax(0, 1fr);
    gap: 4px 12px;
    align-items: baseline;
    padding: 5px 0;
    border-top: 1px solid var(--line);
  }

  .changes .t {
    color: var(--ink3);
  }

  .changes .nm {
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .changes .why {
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .dim {
    color: var(--ink3);
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  @media (max-width: 760px) {
    .changes li {
      grid-template-columns: 76px minmax(0, 1fr);
    }

    .changes .tr,
    .changes .why {
      grid-column: 2;
    }

    .rs li {
      grid-template-columns: 20px minmax(72px, 110px) minmax(0, 1fr) 58px;
    }

    .tbl {
      font-size: var(--fs-12);
    }
  }
</style>
