<script lang="ts">
  /**
   * 종목 요약 맨 위 — 종목 종합 전망(§19.2 `ui.instrument_outlook.v1`, 2026-09-28 대표님 "종목을 검색하면 자체 시나리오 생성 알고리즘을
   * 그 종목에 대입해 바로 시나리오 산출 … 요약에 다 들어가야").
   * ① 한 줄 결론 네 행(패턴 · 시나리오 · 관점 · 꿀종목) — 서버 결론 코드를 사전으로 옮긴 글자(판정은 서버 규칙표).
   * ② AI 요약(로컬 LLM 해설, 문장마다 근거 사실 — 올리면 사실 원문) — 없으면 없음과 사유, 생성 중이면 생성 중.
   * ③ [근거 펼치기] — 추세 템플릿·박스·52주 · S04 시나리오(시장 후보 카드와 같은 그리기) · 모아가기/꿀종목 · 지평 점수 · 규칙표 · 사실 원문.
   * 원천은 자동매매와 같다: 러너와 같은 함수·같은 lake 완료 일봉(서버가 보장). 화면은 값·판정을 만들지 않는다.
   */
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Term from '../../widgets/Term.svelte';
  import Mark from '../../widgets/state/Mark.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import LoadingNote from '../../widgets/state/LoadingNote.svelte';
  import ScenarioRequestView from '../discover/ScenarioRequestView.svelte';
  import { OutlookTracker, summaryActive } from './outlook.svelte';
  import { horizonScoresText, outlookLines, ruleRowLabel, ruleTitle, trendValuesText } from './outlookView';
  import { priceText } from './view';

  let { market, symbol }: { market: 'KR' | 'US'; symbol: string } = $props();

  const t = new OutlookTracker(true);
  $effect(() => {
    t.set(market, symbol);
  });
  $effect(() => () => t.stop());

  const d = $derived(t.data);
  const lines = $derived(d ? outlookLines(d) : null);
  const factText = $derived(new Map((d?.facts ?? []).map((f) => [f.id, f.text])));
  const cite = (ids: string[]) => ids.map((id) => `· ${factText.get(id) ?? id}`).join('\n');
  const sum = $derived(d?.summary ?? null);
  const w52 = $derived(d?.pattern?.week52 ?? null);
  const hs = $derived(d ? horizonScoresText(d) : '');
</script>

<div class="ol">
  {#if d && lines}
    <p class="asof">
      {#if d.basis?.last_trade_date}일봉 {d.basis.last_trade_date} 종가 기준{:else}일봉 없음{/if}
      {#if d.basis?.fresh === false}<Mark reason={d.basis.stale_reason ?? '일봉이 직전 거래일보다 오래됨'} tone="warn" />{/if}
      · 러너와 같은 판정 함수 · 분석용(주문·후보 등록 없음)
    </p>
    <dl class="rows">
      <div class="row">
        <dt>차트 패턴</dt>
        <dd>
          <b>{lines.pattern}</b>
          {#if w52?.position_pct !== null && w52?.position_pct !== undefined}<span class="k">52주 범위 {w52.low} ~ {w52.high} 중 {w52.position_pct.toFixed(1)}% 지점</span>{/if}
        </dd>
      </div>
      <div class="row">
        <dt>시나리오</dt>
        <dd>
          <b>{lines.scenario}</b>
          {#if d.s04?.scenario}
            {@const sc = d.s04.scenario}
            <span class="k tnum">트리거 {priceText(sc.entry)} · 손절 {priceText(sc.stop)} · 1차 {priceText(sc.take_profit.tp1)} · 2차 {priceText(sc.take_profit.tp2)}{sc.expiry_at ? ` · ${kstStamp(sc.expiry_at, now.minute)}까지` : ''}</span>
          {:else if d.s04?.verdict.reason}
            <span class="k" use:tip={d.s04.verdict.reason}>{d.s04.verdict.reason}</span>
          {/if}
        </dd>
      </div>
      <div class="row">
        <dt>관점</dt>
        <dd>
          <b>{lines.horizon}</b>
          {#if hs}<span class="k tnum">{hs}</span>{/if}
          {#if d.horizons.stale}<Mark reason={`지평 점수 분석 기준 ${d.horizons.age_hours ?? '?'}시간 전 — 오래된 분석`} tone="warn" />{/if}
          {#if !hs && d.horizons.blank_reason}<span class="k">{d.horizons.blank_reason}</span>{/if}
        </dd>
      </div>
      <div class="row">
        <dt>꿀종목</dt>
        <dd>
          <b>{lines.gem}</b>
          {#if d.acc?.gem_blank_reason && !d.acc.grade}<span class="k" use:tip={d.acc.gem_blank_reason}>①~③ 입력 자료 없음</span>{/if}
        </dd>
      </div>
    </dl>

    <div class="ai" aria-live="polite">
      {#if sum?.status === 'READY'}
        {#each sum.paragraphs as p, i (p.topic + i)}
          <p class="para"><span class="topic">{p.label}</span>{#each p.sentences as s, j (j)}<span class="sent" use:tip={cite(s.fact_ids)}>{s.text}</span>{' '}{/each}</p>
        {/each}
        {#if sum.caveats}<p class="para dim">{sum.caveats}</p>{/if}
        <p class="meta">AI 해설 — 문장마다 위 사실만 인용(올리면 원문) · 해설 전용, 매매 판단 아님{sum.model ? ` · 로컬 ${sum.model}` : ''}{sum.generated_at ? ` · ${kstStamp(sum.generated_at, now.minute)}` : ''}</p>
      {:else if summaryActive(d) || t.busy}
        <LoadingNote label="AI 요약" verb={sum?.status === 'QUEUED' ? '생성 대기' : t.busy && !summaryActive(d) ? '요청 보내는 중' : '생성 중'} detail={sum?.worker_silent ? (sum.worker_reason ?? '처리 작업 응답 없음') : null} since={t.summarySince} always />
        <SkLines lines={3} />
      {:else if sum && (sum.status === 'FAILED' || sum.status === 'LLM_UNAVAILABLE' || sum.status === 'UNAVAILABLE')}
        <p class="dim">
          {say('outlookSummary', sum.status)} — {sum.blank_reason ?? '사유 없음'}
          <button type="button" class="ask" onclick={() => t.ask()} disabled={t.busy}>다시 요청</button>
        </p>
      {:else if t.postError}
        <p class="dim">AI 요약 요청 실패 — {t.postError} <button type="button" class="ask" onclick={() => t.ask()} disabled={t.busy}>다시 요청</button></p>
      {:else}
        <p class="dim">AI 요약 없음 {#if d.csrf_token}<button type="button" class="ask" onclick={() => t.ask()} disabled={t.busy}>요약 만들기</button>{/if}</p>
      {/if}
    </div>

    <details class="why">
      <summary>근거 펼치기 — 판정 항목 · 규칙표 · 사실 원문</summary>

      {#if d.pattern}
        <h3 class="sub">차트 패턴 <span class="dim">— 러너 판정 커널(완료 일봉)</span></h3>
        <dl class="read">
          {#each d.pattern.trend?.items ?? [] as it (it.key)}
            <div><dt><Term domain="outlookTrend" code={it.key} /></dt><dd><Term domain="outlookVerdict" code={it.verdict} /> <span class="dim tnum">{trendValuesText(it.values)}</span></dd></div>
          {/each}
          {#if d.pattern.trend && !d.pattern.trend.evaluated}<div><dt>추세 템플릿</dt><dd class="dim">{d.pattern.trend.blank_reason}</dd></div>{/if}
          {#if d.pattern.box}
            <div><dt>80거래일 박스</dt><dd><Term domain="outlookVerdict" code={d.pattern.box.verdict} />{#if d.pattern.box.reason}<span class="dim"> — {d.pattern.box.reason}</span>{/if}</dd></div>
          {/if}
          {#if w52}
            <div><dt>52주 범위</dt><dd class="tnum">{#if w52.position_pct !== null}{w52.low} ~ {w52.high} · 종가 {w52.close} · {w52.position_pct.toFixed(1)}%{:else}<span class="dim">{w52.blank_reason}</span>{/if}</dd></div>
          {/if}
        </dl>
      {/if}

      {#if d.s04}
        <h3 class="sub">스윙 돌파 시나리오(S04) <span class="dim">— 시장 후보 카드와 같은 계산</span></h3>
        <ScenarioRequestView s={d.s04} {market} />
      {/if}

      {#if d.acc}
        <h3 class="sub">모아가기 · 꿀종목 <span class="dim">— STRATEGY §3-2 · §7-2</span></h3>
        <dl class="read">
          {#if d.acc.gate}
            <div>
              <dt>시장 방향 게이트{d.acc.gate.benchmark ? `(${d.acc.gate.benchmark})` : ''}</dt>
              <dd>{#if d.acc.gate.verdict}<Term domain="outlookGate" code={d.acc.gate.verdict} /> <span class="dim tnum">종가 {priceText(d.acc.gate.close)} · 50일 {priceText(d.acc.gate.sma50)} · 200일 {priceText(d.acc.gate.sma200)}{d.acc.gate.as_of ? ` · ${d.acc.gate.as_of}` : ''}</span>{:else}<span class="dim">{d.acc.gate.blank_reason}</span>{/if}</dd>
            </div>
          {/if}
          {#each d.acc.conditions as c (c.key)}
            <div><dt>{c.label}</dt><dd><Term domain="outlookVerdict" code={c.verdict} />{#if c.notes.length}<span class="dim"> — {c.notes.join(' · ')}</span>{/if}</dd></div>
          {/each}
          {#if d.acc.eligibility}
            <div><dt>편입 자격</dt><dd><Term domain="outlookAcc" code={d.acc.eligibility.verdict} /> <span class="dim">{d.acc.eligibility.parts.map((p) => `${p.label} ${say('outlookVerdict', p.verdict)}`).join(' · ')}</span></dd></div>
          {/if}
        </dl>
        {#if d.acc.tranche_text}<p class="line">{d.acc.tranche_text}</p>{/if}
        {#if d.acc.runner_execution?.text}<p class="line" use:tip={[d.acc.runner_execution.code, d.acc.runner_execution.no_trade_reason].filter(Boolean).join(' · ') || null}>{d.acc.runner_execution.text}</p>{/if}
      {/if}

      <h3 class="sub">관점별 지평 점수 <span class="dim">— 연구용 사전 점수(주문 입력 아님) · 지평끼리 합산 없음{d.horizons.analysis_basis ? ` · ${say('outlookBasis', d.horizons.analysis_basis)}` : ''}{d.horizons.pit_cutoff ? ` · ${kstStamp(d.horizons.pit_cutoff, now.minute)}` : ''}</span></h3>
      {#if d.horizons.scores.length}
        <dl class="read">
          {#each d.horizons.scores as h (h.horizon)}
            <div>
              <dt><Term domain="scoreHorizon" code={h.horizon} /></dt>
              <dd class="tnum">{#if h.score !== null}<b>{h.score.toFixed(1)}</b>{h.grade ? ` · ${h.grade}` : ''} · {/if}<Term domain="horizonStatus" code={h.status} />{#if h.coverage !== null}<span class="dim"> · 근거 {Math.round(h.coverage * 100)}%</span>{/if}{#if h.missing_evidence.length}<span class="dim"> · 빠진 근거 {#each h.missing_evidence as m, i (m)}{i ? ', ' : ''}<Term domain="researchCode" code={m} />{/each}</span>{/if}</dd>
            </div>
          {/each}
        </dl>
      {:else}
        <p class="line">{d.horizons.blank_reason ?? '지평 점수 없음'}</p>
      {/if}
      {#if d.horizons.compare}<p class="line">비교 — <Term domain="outlookHorizon" code={d.horizons.compare.code} />{d.horizons.compare.reason ? ` · ${d.horizons.compare.reason}` : ''}</p>{/if}

      <h3 class="sub">규칙표 <span class="dim">— 서버가 판정에 쓴 판본</span></h3>
      {#each Object.values(d.rules ?? {}) as r, i (i)}
        {@const rule = r as { id?: string; rows?: { code?: string; part?: string; when?: string }[]; note?: string }}
        <p class="line"><b>{ruleTitle(rule.id)}</b> <span class="dim">판본 {rule.id}</span></p>
        <ul class="rules">
          {#each rule.rows ?? [] as row, j (j)}<li><span class="k">{ruleRowLabel(rule.id, row)}</span> — {row.when}</li>{/each}
        </ul>
        {#if rule.note}<p class="line dim">{rule.note}</p>{/if}
      {/each}

      <h3 class="sub">사실 원문 <span class="dim">— 요약이 인용하는 목록 · 각 사실의 기준일·원천</span></h3>
      <ol class="facts">
        {#each d.facts as f (f.id)}
          <li><span>{f.text}</span> <span class="dim">({f.as_of ?? '기준일 없음'} · {say('outlookSource', f.source, f.source ?? '—')})</span></li>
        {/each}
      </ol>
    </details>
  {:else if t.error}
    <p class="dim">종합 전망을 받지 못함 — {t.error.message} <button type="button" class="ask" onclick={() => t.retry()} disabled={t.pending}>{t.pending ? '다시 받는 중…' : '다시'}</button></p>
  {:else}
    <SkLines lines={4} label="종합 전망" since={t.since} />
  {/if}
</div>

<style>
  .ol {
    display: grid;
    gap: 10px;
    min-width: 0;
  }

  .asof,
  .meta,
  .dim,
  .line,
  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .rows {
    display: grid;
    min-width: 0;
  }

  .row {
    display: grid;
    grid-template-columns: 104px minmax(0, 1fr);
    column-gap: 12px;
    padding: 7px 0;
    border-bottom: 1px solid var(--line);
    align-items: baseline;
  }

  dt {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .row dd {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 12px;
    min-width: 0;
    font-size: var(--fs-14);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  b {
    font-weight: 600;
  }

  .ai {
    display: grid;
    gap: 6px;
    min-width: 0;
  }

  .para {
    font-size: var(--fs-14);
    line-height: 1.6;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .topic {
    font-size: var(--fs-12);
    color: var(--ink3);
    margin-right: 8px;
  }

  .sent {
    cursor: help;
  }

  .ask {
    margin-left: 8px;
    padding: 2px 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-12);
    color: var(--ink);
    background: var(--s1);
  }

  .ask:hover {
    background: var(--s2);
  }

  .why {
    border-top: 1px solid var(--line);
    padding-top: 8px;
    min-width: 0;
  }

  .why > summary {
    cursor: pointer;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .sub {
    margin-top: 14px;
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .read {
    display: grid;
    gap: 2px;
    min-width: 0;
  }

  .read div {
    display: grid;
    grid-template-columns: minmax(0, 12em) minmax(0, 1fr);
    gap: 8px;
    padding: 4px 0;
    border-bottom: 1px solid var(--line);
    align-items: baseline;
  }

  .read dd {
    font-size: var(--fs-13);
    color: var(--ink);
    overflow-wrap: anywhere;
    min-width: 0;
  }

  .rules,
  .facts {
    margin: 4px 0 0 18px;
    display: grid;
    gap: 3px;
    font-size: var(--fs-12);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  @media (max-width: 640px) {
    .row,
    .read div {
      grid-template-columns: minmax(0, 1fr);
      row-gap: 2px;
    }
  }
</style>
