<script lang="ts">
  /**
   * 러너 후보 서랍(P-02)의 러너 기록 구획 — ③(리드 6e 2026-10-14): 후보 상세는 러너 자신의 기록이다(구 스캔 행 카드는 없앴다).
   * - 등급 · 화면: 러너가 시나리오 평가 문서에 다시 적은 `candidate_grade` — S04 = §3-3 등급 · 적중/빠진 축 · 플레이북 점수와 축 ·
   *   §5-2 원천, 그 밖의 패키지 = "등급 규칙 없는 패키지"(빈칸이 아니다)와 화면 사실(종가 · ATR(14)·RVOL · 시가총액 · 추세 템플릿/상태 ·
   *   상대강도 · 섹터). 문서가 없으면 레지스트리 원인(`reasonTerm`)만.
   * - 검색식 13: 통과 · 탈락 지점(관문) · 판정 못 함(처음 관문) — 이름·관문은 사전.
   * - 발견 태그: `candidate_tag` 행(발견 뒤 한 번 기록) — 가족별 있는 태그와 판정 못 한 태그(접어 둠), 상태와 까닭.
   * - 자본 순위: 셋업 쌍의 배포 고정 우선순위 표 자리(계획기 `plan::rank_of` 그대로) 또는 서버 사유.
   * 값·판정을 만들지 않는다: 코드는 사전 말, 문장은 서버·생산자 원문, 서버가 이 칸을 아직 내지 않으면 그 칸을 그리지 않는다.
   */
  import type { CandidateGrade, ScreenerReading } from '../../data/candidateGrade';
  import type { CandidateTags, CapitalRank, RuntimeMarket } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { reasonTerm, type ReasonRefLike } from '../../reasons.svelte';
  import Mark from '../../widgets/state/Mark.svelte';
  import Term from '../../widgets/Term.svelte';
  import { barDay, capText, causeText, priceText, rsText, scanText, scoreText, screenerText, sectorText, tagGroups, tagText, trendText } from '../../pages/discover/view';
  import { tip } from '../tooltip.svelte';

  let {
    grade,
    tags,
    rank,
    market,
  }: { grade: CandidateGrade | null; tags: CandidateTags | null; rank: CapitalRank | null; market: RuntimeMarket | null } = $props();

  /** 가격 단위 — 시장을 모르면(서버가 시장을 못 정함) 미장 자릿수로 두지 않고 국장 정수로도 두지 않는다: 원문 숫자. */
  const px = (v: number | null) => (market ? priceText(v, market) : v === null ? '—' : String(v));

  function cause(ref: ReasonRefLike): { text: string; tip: string | null } {
    const t = reasonTerm(ref);
    return { text: t.text, tip: t.detail };
  }

  function counts(list: readonly ScreenerReading[]): string {
    const n = (v: ScreenerReading['verdict']) => list.filter((s) => s.verdict === v).length;
    const none = list.filter((s) => s.verdict === null).length;
    const parts = [`${say('screenerVerdict', 'MATCH')} ${n('MATCH')}`, `${say('screenerVerdict', 'DIED_AT')} ${n('DIED_AT')}`, `${say('screenerVerdict', 'UNDECIDED')} ${n('UNDECIDED')}`];
    if (none) parts.push(`검색식 층 없음 ${none}`);
    return parts.join(' · ');
  }

  const SOURCE: Record<string, string> = { true: '맞음 — 원천 하나 이상', false: '아님 — 원천 전부 판정 아님' };
  const groups = $derived(tags ? tagGroups(tags) : []);
</script>

<!-- 등급 · 화면 -->
{#if grade !== null}
  <h3>
    등급 · 화면
    <span class="dim">러너 평가 문서</span>
  </h3>
  {#if grade.blank_reason && grade.kind !== 'absent'}
    <p class="note"><Mark reason={grade.blank_reason} tone="warn" label="게시 낡음" /> {grade.blank_reason}</p>
  {/if}
  {#if grade.kind === 'card'}
    <!-- 세대 29: 러너 일일 후보 기록의 카드(계획기 점수 카드) — 러너가 진입을 받는 등급. 값은 서버 그대로. -->
    <dl class="kv">
      <div>
        <dt>등급</dt>
        <dd>
          <b class="grade">{grade.grade}</b>
          <span class="dim"> · 러너 일일 후보 기록 카드 · {grade.card_session} 세션{grade.card_setup ? ` · 셋업 ${say('setup', grade.card_setup, grade.card_setup)}` : ''}{grade.card_score_ppm !== null ? ` · 점수 ${(grade.card_score_ppm / 10_000).toFixed(1)}` : ''}</span>
        </dd>
      </div>
      <div>
        <dt>진입</dt>
        <dd>
          {grade.starter_grade ? `러너 진입 등급(${grade.admitted_grades}) 안 — 진입을 받음` : `러너 진입 등급(${grade.admitted_grades}) 밖 — 진입을 받지 않음`}
          {#if grade.admitted_reason}<span class="dim"> · {grade.admitted_reason}</span>{/if}
        </dd>
      </div>
    </dl>
  {:else if grade.kind === 'absent'}
    {#if grade.cause}
      {@const c = cause(grade.cause)}
      <p class="dim" use:tip={c.tip}>{c.text}</p>
    {:else if grade.blank_reason}
      <p class="dim">{grade.blank_reason}</p>
    {:else}
      <p class="dim">러너 평가 문서 없음 — 서버가 원인 코드를 싣지 않은 옛 응답</p>
    {/if}
  {:else}
    {@const sc = grade.screen}
    <dl class="kv">
      {#if grade.kind === 'graded'}
        <div>
          <dt>등급</dt>
          <dd>
            <b class="grade">{grade.grade}</b>
            {#if grade.axes_hit.length}
              · 적중 {#each grade.axes_hit as a, i (a)}{i > 0 ? ', ' : ''}<span use:tip={say('gradeAxisRule', a, a)}><Term domain="axis" code={a} /></span>{/each}
            {:else}
              · 적중 축 없음
            {/if}
            {#if grade.a_reachable}<span class="dim"> · 판정 못 한 축이 A 로 올릴 수 있음</span>{/if}
          </dd>
        </div>
        {#if grade.axes_missing.length}
          <div>
            <dt>빠진 축</dt>
            <dd>
              {#each grade.axes_missing as m (m.axis)}
                <span class="line"><Term domain="axis" code={m.axis} /> · <Term domain="axisOutcome" code={m.outcome} />{#if m.why}<span class="dim"> — {m.why}</span>{/if}</span>
              {/each}
            </dd>
          </div>
        {/if}
        {#if grade.playbook}
          {@const pb = grade.playbook}
          <div>
            <dt>플레이북 점수</dt>
            <dd>
              <Term domain="strategy" code={pb.playbook} /> <b class="tnum">{scoreText(pb.score)}</b>
              {#if pb.range_lo !== pb.range_hi || pb.score === null}<span class="dim tnum"> · 판정 못 한 축이 허락하는 범위 {scoreText(pb.range_lo)}–{scoreText(pb.range_hi)}{pb.range_may_lack_score ? ' · 점수가 없을 수도 있음' : ''}</span>{/if}
              <span class="axes">
                {#each pb.axes as a (a.axis)}
                  <span use:tip={a.why}><Term domain="scoreAxis" code={a.axis} /> <span class="tnum">{a.score !== null ? scoreText(a.score) : say('scoreState', a.state, a.state)}</span></span>
                {/each}
              </span>
            </dd>
          </div>
        {/if}
        <div>
          <dt>스타터 원천</dt>
          <dd>
            {grade.source_eligible === null ? '판정 못 함' : SOURCE[String(grade.source_eligible)]}
            {#if grade.source_tags.length} · {#each grade.source_tags as t, i (t)}{i > 0 ? ', ' : ''}<Term domain="tag" code={t} />{/each}{/if}
            <span class="dim"> · 스타터가 읽는 등급 {grade.starter_grade ?? '— 판정 못 한 축이 남아 A 가능성이 열려 있음'}{grade.hidden_gem_grade ? ` · 꿀종목 등급 ${grade.hidden_gem_grade}` : ''}</span>
          </dd>
        </div>
      {:else}
        <div>
          <dt>등급</dt>
          <dd>등급 규칙 없는 패키지 <span class="dim">· 이 패키지에는 등급 규칙이 없다 — 러너는 화면과 검색식만 기록</span></dd>
        </div>
      {/if}
      <div>
        <dt>후보 유형</dt>
        <dd>
          {#if grade.candidate_types === null}<span class="dim">스캔 봉 없음 — {causeText(grade.screen?.causes.scan ?? null)}</span>
          {:else if grade.candidate_types.length === 0}<span class="dim">해당 유형 없음</span>
          {:else}{#each grade.candidate_types as t, i (t)}{i > 0 ? ' · ' : ''}<Term domain="strategy" code={t} />{/each}{/if}
        </dd>
      </div>
      {#if sc}
        {@const scan = market ? scanText(sc, market) : null}
        {@const trend = trendText(sc)}
        {@const rs = rsText(sc.rs)}
        {@const sector = sectorText(sc.sector)}
        {@const cap = market ? capText(sc, market) : null}
        <div><dt>기준 일봉 · 종가</dt><dd class="tnum" use:tip={sc.as_of_bar ? `세션 이름표 ${kstStamp(sc.as_of_bar, now.minute)}` : null}>{barDay(sc.as_of_bar) ?? '—'} · {px(sc.close)}</dd></div>
        {#if scan}<div><dt>ATR(14) · RVOL</dt><dd class="tnum">{scan.text}{#if scan.why} <Mark reason={scan.why} tone="muted" label="ATR·RVOL" />{/if}</dd></div>{/if}
        {#if cap}<div><dt>시가총액</dt><dd class="tnum">{cap.text}{#if cap.why} <Mark reason={cap.why} tone="muted" label="시가총액" />{/if}</dd></div>{/if}
        <div><dt>추세</dt><dd>{trend.text}{#if trend.why} <Mark reason={trend.why} tone="muted" label="추세" />{/if}</dd></div>
        <div><dt>상대강도</dt><dd class="tnum" use:tip={rs.why}>{rs.text}</dd></div>
        <div><dt>섹터</dt><dd use:tip={sector.why}>{sector.text}</dd></div>
      {:else}
        <div><dt>화면</dt><dd class="dim">이 문서에 화면 사실 칸이 없음</dd></div>
      {/if}
    </dl>

    <h3>검색식 13 <span class="dim">{counts(grade.screeners)}</span></h3>
    {#if grade.screeners.length === 0}
      <p class="dim">러너 문서에 검색식 답이 없음</p>
    {:else}
      <ul class="rows">
        {#each grade.screeners as s (s.screener)}
          {@const v = screenerText(s)}
          <li class:pass={s.verdict === 'MATCH'}>
            <span class="nm"><Term domain="strategy" code={s.screener} /></span>
            <span>
              {v.verdict}{#if v.gate} · {s.verdict === 'DIED_AT' ? '탈락 지점' : '처음 판정 못 한 관문'} <Term domain="gate" code={v.gate} />{/if}{#if v.note}<span class="dim"> · {v.note}</span>{/if}
            </span>
          </li>
        {/each}
      </ul>
    {/if}
  {/if}
{/if}

<!-- 발견 태그 -->
{#if tags !== null}
  <h3>발견 태그 <span class="dim">발견 뒤 한 번 기록 · 측정용(가중 0)</span></h3>
  {#if tags.cause}
    {@const c = cause(tags.cause)}
    <p class="dim" use:tip={c.tip}>{c.text}</p>
  {:else}
    <p class="sub">
      <Term domain="tagStatus" code={tags.status} />
      {#if tags.screened_at} · 화면 {kstStamp(tags.screened_at, now.minute)}{/if}
      {#if tags.as_of_bar} · 기준 일봉 {barDay(tags.as_of_bar)}{/if}
      {#if tags.why}<span class="dim"> — {tags.why}</span>{/if}
    </p>
    {#if groups.length}
      <dl class="kv">
        {#each groups as grp (grp.family)}
          <div>
            <dt><Term domain="tagFamily" code={grp.family} /></dt>
            <dd>
              {#if grp.present.length}{#each grp.present as t, i (t)}{i > 0 ? ' · ' : ''}<span>{tagText(t)}</span>{/each}{:else}<span class="dim">있는 태그 없음</span>{/if}
              {#if grp.undecided.length}
                <details class="undecided">
                  <summary>판정 못 한 태그 {grp.undecided.length}</summary>
                  <p>{#each grp.undecided as t, i (t)}{i > 0 ? ' · ' : ''}<span>{tagText(t)}</span>{/each}</p>
                </details>
              {/if}
            </dd>
          </div>
        {/each}
      </dl>
    {:else if tags.status === 'TAGGED'}
      <p class="dim">발견 세션 화면에서 붙은 태그 없음</p>
    {/if}
  {/if}
{/if}

<!-- 자본 순위 -->
{#if rank !== null}
  <h3>자본 순위 <span class="dim">배포가 고정한 셋업 우선순위 표 · 계획기와 같은 읽기(1 = 먼저)</span></h3>
  <p class="sub">
    {#if rank.rank !== null}<b class="tnum">{rank.rank}위</b>{:else}<span class="dim">{rank.rank_blank_reason ?? '순위 없음 — 서버가 사유를 싣지 않음'}</span>{/if}
    {#if rank.package}{@const [pid, pver] = rank.package.split('@')} · 패키지 <Term domain="strategy" code={pid} />{#if pver} 판 {pver}{/if}{/if}
  </p>
{/if}

<style>
  h3 {
    margin: 18px 0 8px;
    padding-top: 12px;
    border-top: 1px solid var(--line);
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
  }

  h3 .dim {
    margin-left: 6px;
    font-weight: 400;
  }

  .dim {
    color: var(--ink3);
    font-size: var(--fs-13);
    overflow-wrap: anywhere;
  }

  .note,
  .sub {
    margin: 0 0 6px;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .kv {
    display: grid;
    margin: 0;
  }

  .kv div {
    display: grid;
    grid-template-columns: 128px minmax(0, 1fr);
    gap: 12px;
    padding: 6px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  dt {
    color: var(--ink3);
  }

  dd {
    margin: 0;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .grade {
    font: 600 var(--fs-15) / 1 var(--f-mono);
  }

  .line {
    display: block;
  }

  .axes {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 12px;
    margin-top: 4px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .rows {
    display: grid;
    gap: 4px;
    padding: 0;
    margin: 0;
    list-style: none;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .rows li {
    display: grid;
    grid-template-columns: minmax(9em, 0.9fr) minmax(0, 1.4fr);
    gap: 10px;
    overflow-wrap: anywhere;
  }

  .rows li.pass {
    color: var(--ink);
  }

  .nm {
    color: var(--ink);
  }

  .undecided summary {
    cursor: pointer;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .undecided p {
    margin: 4px 0 0;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  /* 폰 — 128px 이름 칸 두 칸 표를 이름 위 · 값 아래 한 칸으로(값이 좁은 칸에서 글자 단위로 접히지 않게), 접힌 태그 열기 44px. */
  @media (max-width: 760px) {
    .kv div {
      grid-template-columns: minmax(0, 1fr);
      gap: 2px;
      padding: 10px 0;
    }

    dt {
      font-size: 13px;
    }

    dd {
      font-size: 15px;
    }

    .rows li {
      grid-template-columns: minmax(0, 1fr);
      gap: 2px;
      padding: 6px 0;
    }

    .undecided summary {
      display: flex;
      align-items: center;
      min-height: 44px;
      font-size: 13px;
    }

    .undecided p {
      font-size: 13px;
    }
  }
</style>
