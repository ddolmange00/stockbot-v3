<script lang="ts">
  /**
   * 규칙 기반 전망(봇 판단 절 · 2026-10-14 개편 — 옛 종합 탭의 종합 전망) — 종목 종합 전망(§19.2 `ui.instrument_outlook.v1`)의 결론 세 줄
   * (차트 패턴 · 스윙 돌파 시나리오 · 꿀종목)과 [근거 펼치기](추세 템플릿·박스·52주 · S04 시나리오 · 모아가기/꿀종목 · 규칙표 · 사실 원문).
   * 러너와 같은 판정 함수·같은 완료 일봉으로 낸 분석용 결과다(주문·후보 등록 없음). 화면은 값·판정을 만들지 않는다.
   * 옮긴 것: 로컬 LLM 'AI 요약'은 이 페이지에서 뺐다 — 투자 요약 절의 기업 리포트가 그 자리(D1 가). 지평 점수는 근거 절 연구·측정(단타 제외).
   */
  import { kstStamp } from '../../../format';
  import { say } from '../../../glossary';
  import { now } from '../../../now.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import Term from '../../../widgets/Term.svelte';
  import Mark from '../../../widgets/state/Mark.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import ScenarioRequestView from '../../discover/ScenarioRequestView.svelte';
  import { OutlookTracker } from '../outlook.svelte';
  import { outlookLines, ruleRowLabel, ruleTitle, trendValuesText } from '../outlookView';
  import { priceText } from '../view';

  let { market, symbol }: { market: 'KR' | 'US'; symbol: string } = $props();

  // 요약(LLM)을 저절로 청하지 않는다 — 이 칸은 규칙 결과만(D1 가).
  const t = new OutlookTracker(false);
  $effect(() => {
    t.set(market, symbol);
  });
  $effect(() => () => t.stop());

  const d = $derived(t.data);
  const lines = $derived(d ? outlookLines(d) : null);
  const w52 = $derived(d?.pattern?.week52 ?? null);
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
        <dt>꿀종목</dt>
        <dd>
          <b>{lines.gem}</b>
          {#if d.acc?.gem_blank_reason && !d.acc.grade}<span class="k" use:tip={d.acc.gem_blank_reason}>①~③ 입력 자료 없음</span>{/if}
        </dd>
      </div>
    </dl>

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
        <h3 class="sub">모아가기 · 꿀종목 <span class="dim">— 전략 명세의 편입 자격 규칙</span></h3>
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

      <!-- 지평 점수 상세는 아래 [근거 펼쳐 보기] 한 곳(분석 기준 일봉·가격 관측과 함께) — 2026-10-07 같은 값 반복 정리. -->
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
