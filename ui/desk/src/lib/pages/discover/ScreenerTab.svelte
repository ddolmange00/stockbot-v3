<script lang="ts">
  /**
   * 시장 후보 · 회사 순위(§5.3, 계약 §17 `ui.screener.v1` — 2026-10-20 "검색식·태그"에서 이름 바꿈: 가치 · 품질 · 모멘텀으로 회사를 매긴
   * 순위, 러너는 읽지 않음) — 태그 edge 는 유의 태그 한 줄(검증 본문 = 복기·검증 R2),
   * 팩터 스크린(가치·품질·모멘텀 가중과 빠진 축 명시). 같은 배치로 두 시장을 보이고, 생산자가 없는 절은 사유 한 줄.
   * 검색식 영수증(구 Python 국장 표시 스캔의 산출물)은 ③(2026-10-14)에서 없앴다 — 후보마다의 검색식 통과·탈락 지점은 러너 기록
   * (러너 후보 서랍의 검색식 13)에 있다.
   * `significant` 는 생산자의 스크리닝 플래그다 — 증명된 edge 로 쓰지 않는다(문구로 명시).
   * 꿀종목(HIDDEN_GEM) 입력 = 생산자 스냅샷과 **백엔드 커널의** 4조건 판정·등급(화면은 판정하지 않는다) · 원천 없는 입력과
   * 대표님 결정이 필요한 열린 항목을 서버 문장 그대로.
   */
  import { GEM_CONDITIONS, type DiscoverMarket, type GemCondition } from '../../data/discover';
  import { say } from '../../glossary';
  import { reasonText } from '../../blank';
  import { demandTopics, desk } from '../../data/client.svelte';
  import { cellEntries } from '../../data/reason';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import Term from '../../widgets/Term.svelte';
  import Section from '../auto/Section.svelte';
  import RowDefects from '../brief/RowDefects.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import { discoverState as st } from './state.svelte';
  import { countText } from './view';
  import ScreenerRankBoard from './ScreenerRankBoard.svelte';

  $effect(() => demandTopics('discover-screener', ['screener']));

  const topic = $derived(desk.screener);
  const nf2 = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 2 });
  const nf3 = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 3 });

  function share(value: unknown): string {
    return typeof value === 'number' && Number.isFinite(value) ? `${nf2.format(value * 100)}%` : '—';
  }

  // SB-52: 칸의 빈 사유 항목은 비중 목록의 항목이 아니다(data/reason.ts cellEntries).
  function entries(o: Readonly<Record<string, unknown>> | null): [string, unknown][] {
    return o ? cellEntries(o) : [];
  }

  // 팩터 스크린 행은 회사순위 판(섹터 묶음 · 묶음마다 10행씩, 처음엔 두 묶음만 펼침 — 2026-10-11 감사의 2,418행 한 번에 그리기 방지 그대로).
  let factorFor = '';
  // 꿀종목 입력 표도 20행씩(행마다 조건 네 칸의 근거 문장이 길다).
  const GEM_STEP = 20;
  let gemLimit = $state(GEM_STEP);
  $effect.pre(() => {
    const m = st.screenerMarket;
    if (m !== factorFor) {
      factorFor = m;
      gemLimit = GEM_STEP;
    }
  });

  function marketWord(m: DiscoverMarket): string {
    return m === 'KR' ? '국장' : '미장';
  }

  const GEM_LABEL: Record<GemCondition, string> = { quality: '① 품질', neglect: '② 소외', catalyst: '③ 촉매', chart: '④ 차트' };
  const INPUT_LABEL: Record<string, string> = {
    financials: '재무',
    coverage: '리포트 커버리지',
    holdings: '외국인·기관 보유율',
    buybacks: '자사주 취득',
    insider: '내부자 거래',
    flows: '외국인·기관 수급',
    earnings: '실적 발표',
  };

  function pairs(p: [string, number][]): string {
    return p.map(([k, n]) => `${say('gemVerdict', k, k)} ${countText(n)}`).join(' · ');
  }
</script>

<div class="screener">
  <div class="bar">
    <Segmented
      label="시장"
      options={[
        { id: 'KR', label: '국장' },
        { id: 'US', label: '미장' },
      ]}
      value={st.screenerMarket}
      onchange={(m) => (st.screenerMarket = m)}
    />
  </div>
  <TopicBody state={topic} topic="screener">
    {#snippet skeleton()}<SkLines lines={10} />{/snippet}
    {#snippet children(env)}
      {@const market = st.screenerMarket}
      {@const m = env.data.markets[market]}
      <div class="grid">
        <!-- 팩터 스크린 -->
        <div class="wide">
          <Section
            id="{market}-factor"
            title="{marketWord(market)} 팩터 스크린"
            meta={m.factor_screen ? { tone: 'muted', text: `등재일 ${m.factor_screen.trading_date ?? '—'} · 순위 매긴 ${countText(m.factor_screen.ranked_count)}/${countText(m.factor_screen.universe_count)}` } : null}
          >
            {#if m.factor_screen}
              {@const f = m.factor_screen}
              <p class="line">
                가중
                {#each entries(f.weights) as [k, v], i (k)}{i > 0 ? ' · ' : ' '}<Term domain="factorFamily" code={k} /> {share(v)}{/each}
                {#if f.design_weight_covered !== null} · 설계 가중 충족 {share(f.design_weight_covered)}{/if}
              </p>
              {#if f.missing_design_axes && f.missing_design_axes.length}
                <p class="line warn">빠진 축 {#each f.missing_design_axes as ax, i (ax)}{i > 0 ? ' · ' : ''}<Term domain="factorFamily" code={ax} />{/each}</p>
              {/if}
              {#if f.realized_axis_exposure}
                <p class="line dim">실현 노출 {#each entries(f.realized_axis_exposure) as [k, v], i (k)}{i > 0 ? ' · ' : ' '}<Term domain="factorFamily" code={k} /> {share(v)}{/each}</p>
              {/if}
              {#if f.exclusion_top.length}
                <p class="line dim">
                  제외 사유 상위 {#each f.exclusion_top as x, i (x.reason)}{i > 0 ? ' · ' : ' '}<Term domain="exclusion" code={x.reason} /> {countText(x.count)}{/each}
                  {f.exclusion_reason_count > f.exclusion_top.length ? ` (사유 ${f.exclusion_reason_count}종 중)` : ''}
                </p>
              {/if}
              <ScreenerRankBoard {f} {market} />
            {:else}
              <p class="blank">{marketWord(market)} 팩터 스크린 — {reasonText(m.factor_screen_blank_reason)}</p>
            {/if}
          </Section>
        </div>

        <!-- 태그 edge 한 줄 -->
        <div class="wide">
          <Section id="{market}-tags" title="태그 적중 한 줄" action={{ href: '/auto/review', label: '복기·검증 →' }}>
            {#if m.tag_edge}
              {@const t = m.tag_edge}
              <p class="line">
                {t.report_date ?? '—'} 리포트 · 태그 {countText(t.n_tags)}개(FDR 대상 {countText(t.n_tags_in_fdr_family)}) 중 유의 {countText(t.n_significant)}개
                <span class="dim" use:tip={'생산자의 스크리닝 플래그 — 증명된 edge 가 아니다. 가중 자격 판정은 복기·검증에서.'}>· {t.fdr_method ?? '—'} q ≤ {t.fdr_level ?? '—'}</span>
              </p>
              {#if t.significant.length}
                <ul class="tags">
                  {#each t.significant as s, i (s.tag ?? i)}
                    <li>
                      <Term domain="tag" code={s.tag} />
                      <span class="dim tnum">처치 {countText(s.treat_n)} · 적중 {share(s.pooled_treat_rate)} vs 대조 {share(s.pooled_control_rate)} · q {s.q_value === null ? '—' : nf3.format(s.q_value)}</span>
                    </li>
                  {/each}
                </ul>
              {/if}
            {:else}
              <p class="blank">{marketWord(market)} 태그 edge — {reasonText(m.tag_edge_blank_reason)}</p>
            {/if}
          </Section>
        </div>

        <!-- 꿀종목(HIDDEN_GEM) 입력 — 백엔드 커널 판정 -->
        <div class="wide">
          <Section
            id="{market}-gem"
            title="{marketWord(market)} 꿀종목 4조건"
            meta={m.hidden_gem
              ? { tone: 'muted', text: `기준 ${m.hidden_gem.snapshot.as_of_date ?? '—'} 마감 · 판정일 ${m.hidden_gem.decision_date ?? '—'} · 종목 ${countText(m.hidden_gem.counts.instruments)}` }
              : null}
          >
            {#if m.hidden_gem}
              {@const g = m.hidden_gem}
              <p class="line">
                등급 {#each g.counts.grades as [k, n], i (k)}{i > 0 ? ' · ' : ' '}{k} {countText(n)}{/each} · 등급 미정 {countText(g.counts.undecided)}
                · 조건 하나 이상 충족 {countText(g.counts.met_any)}
                {#if g.snapshot.produced_at}<span class="dim"> · 생산 {kstStamp(g.snapshot.produced_at, now.minute)}</span>{/if}
              </p>
              <ul class="gem-counts">
                {#each GEM_CONDITIONS as c (c)}
                  <li><span class="nm">{GEM_LABEL[c]}</span><span class="dim tnum">{pairs(g.counts.conditions[c])}</span></li>
                {/each}
              </ul>
              {#if g.unsupported.length}
                <p class="note">원천 없는 입력 — {#each g.unsupported as [k, why], i (k)}{i > 0 ? ' · ' : ''}{INPUT_LABEL[k] ?? k}: {why}{/each}</p>
              {/if}
              {#if g.sources.some((x) => x.status !== 'OK')}
                <p class="note warn">
                  {#each g.sources.filter((x) => x.status !== 'OK') as x, i (x.source_id)}{i > 0 ? ' · ' : ''}{x.source_id} {x.status ?? '—'}{x.detail ? ` (${x.detail})` : ''}{/each}
                </p>
              {/if}
              {#if g.rows.length}
                <div class="tbl-wrap">
                  <table class="tbl">
                    <thead>
                      <tr><th>종목</th><th>등급</th>{#each GEM_CONDITIONS as c (c)}<th>{GEM_LABEL[c]}</th>{/each}</tr>
                    </thead>
                    <tbody>
                      {#each g.rows.slice(0, gemLimit) as r (r.code)}
                        <tr>
                          <td class="who">
                            <button type="button" class="link" onclick={(e) => overlays.open('drawer', { type: 'symbol', market, code: r.code }, { returnFocus: e.currentTarget })}>{r.name ?? r.code}</button>
                            <span class="dim mono"> {r.code}</span>
                          </td>
                          <td class="grade" data-l="등급">{r.grade ?? '미정'}</td>
                          {#each GEM_CONDITIONS as c (c)}
                            {@const x = r.conditions[c]}
                            <td class="cond" data-l={GEM_LABEL[c]}>
                              <span class:ok={x.verdict === 'MET'}>{say('gemVerdict', x.verdict, x.verdict)}</span>
                              {#if x.notes.length}<span class="why-line">{x.notes.join(' · ')}</span>{/if}
                            </td>
                          {/each}
                        </tr>
                      {/each}
                    </tbody>
                  </table>
                </div>
                {#if g.rows.length > gemLimit}
                  <button type="button" class="more" onclick={() => (gemLimit += GEM_STEP)}>더 보기 · {g.rows.length - gemLimit}종목 남음</button>
                {/if}
                {#if g.rows_total !== null && g.rows_total > g.rows.length}<p class="note">조건 충족 종목 {countText(g.rows_total)} 중 {g.rows.length}개(충족 수가 많은 순)</p>{/if}
              {:else}
                <p class="note">조건을 하나라도 충족한 종목 없음</p>
              {/if}
              <p class="line">대표님 결정이 필요한 항목(결정 전까지 모든 해석이 같은 답일 때만 판정)</p>
              <ul class="rulings">
                {#each g.open_rulings as o (o.part)}<li><span class="nm">{o.part}</span> {o.ruling}</li>{/each}
              </ul>
              {#if g.refused_files.length}
                <p class="note warn">읽지 않은 스냅샷 파일 {#each g.refused_files as f, i (f.file)}{i > 0 ? ' · ' : ''}{f.file}: {f.reason}{/each}</p>
              {/if}
            {:else}
              <p class="blank">{marketWord(market)} 꿀종목 입력 — {m.hidden_gem_blank_reason ?? '서버 반영 전 응답 — 꿀종목 절 없음'}</p>
            {/if}
          </Section>
        </div>
      </div>
      <RowDefects defects={env.data.row_defects} />
    {/snippet}
  </TopicBody>
</div>

<style>
  .screener {
    display: grid;
    gap: var(--sp-16);
    min-width: 0;
  }

  .grid {
    display: grid;
    row-gap: var(--sp-32);
  }

  .wide {
    min-width: 0;
  }

  .note,
  .blank {
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .dim {
    color: var(--ink3);
  }

  .warn {
    color: var(--ink);
  }

  .line {
    font-size: var(--fs-14);
    color: var(--ink2);
    margin-bottom: 6px;
    overflow-wrap: anywhere;
  }

  .tags {
    display: grid;
    gap: 4px;
    padding: 0;
    margin: 0;
    list-style: none;
    font-size: var(--fs-14);
  }

  .more {
    justify-self: start;
    margin-top: 8px;
    padding: 4px 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .more:hover {
    background: var(--s2);
  }

  .tbl-wrap {
    overflow-x: auto;
    margin-top: 8px;
  }

  .tbl {
    width: 100%;
    min-width: 760px;
    border-collapse: collapse;
    font-size: var(--fs-14);
  }

  .tbl th {
    padding: 0 8px 8px 0;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    text-align: left;
    white-space: nowrap;
  }

  .tbl td {
    padding: 7px 8px 7px 0;
    border-top: 1px solid var(--line);
    vertical-align: top;
    overflow-wrap: anywhere;
  }

  .gem-counts,
  .rulings {
    display: grid;
    gap: 2px;
    padding: 0;
    margin: 0 0 8px;
    list-style: none;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .gem-counts li {
    display: grid;
    grid-template-columns: 7em minmax(0, 1fr);
    gap: 12px;
  }

  .rulings .nm {
    color: var(--ink);
  }

  .why-line {
    display: block;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .ok {
    color: var(--ink);
    font-weight: 600;
  }

  .link {
    padding: 0;
    font: inherit;
    color: var(--ink);
    background: none;
    border: 0;
    cursor: pointer;
    text-align: left;
  }

  .link:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  /* 폰(≤ 760px): 꿀종목 표는 가로로 밀지 않고 종목마다 [이름 · 등급] / 조건 네 칸(2 × 2, 칸 이름은 칸 위에)으로 쌓는다. */
  @media (max-width: 760px) {
    .screener {
      gap: 10px;
    }

    .grid {
      row-gap: 20px;
    }

    .line {
      font-size: var(--fs-13);
      line-height: 1.4;
      margin-bottom: 4px;
    }

    .note,
    .blank {
      font-size: var(--fs-12);
      line-height: 1.4;
    }

    .tags {
      font-size: var(--fs-13);
    }

    .gem-counts,
    .rulings {
      font-size: var(--fs-12);
      line-height: 1.4;
    }

    .gem-counts li {
      grid-template-columns: 4.5em minmax(0, 1fr);
      gap: 8px;
    }

    .tbl-wrap {
      overflow-x: visible;
      margin-top: 4px;
    }

    .tbl {
      min-width: 0;
      font-size: var(--fs-13);
    }

    .tbl thead {
      display: none;
    }

    .tbl tbody,
    .tbl tr {
      display: block;
    }

    .tbl tr {
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: 4px 12px;
      padding: 8px 0;
      border-top: 1px solid var(--line);
    }

    .tbl td {
      display: block;
      padding: 0;
      border-top: 0;
      min-width: 0;
    }

    .tbl td.grade {
      text-align: right;
      font-weight: 600;
    }

    .tbl td.grade::before {
      content: attr(data-l) ' ';
      font-weight: 400;
      font-size: var(--fs-12);
      color: var(--ink3);
    }

    .tbl td.cond::before {
      content: attr(data-l);
      display: block;
      font-size: 11.5px;
      color: var(--ink3);
    }

    .why-line {
      display: -webkit-box;
      -webkit-box-orient: vertical;
      -webkit-line-clamp: 3;
      line-clamp: 3;
      overflow: hidden;
      line-height: 1.35;
    }

    .more {
      margin-top: 6px;
    }
  }
</style>
