<script lang="ts">
  /**
   * 시스템 › 상태판(FIX-1025 E14) — 옛 상태 · 데이터 두 탭을 한 화면으로. 요약 한 줄 → 프로세스(감독기 · 자식마다 상태 · 켜진 시각 ·
   * 마지막 기록 · 재시작) → 마지막 자료 시각(러너 맥박 · 시장별 일봉 저장 · 일봉 적재 작업) → 배치 작업 마지막 실행(작업 래퍼 기록) →
   * 서비스 안전 칸 · 장부 · 운영 명령 → 전략 패키지 → 자료 세부(옛 데이터 탭). 판정은 `status.ts` — 감독기 · 러너 · 래퍼가 적은 값 그대로.
   * 글은 한국어만(2026-10-26 정민님 폰 점검): 서비스 id · PID · 실패 원문 · 경로 · 해시 · 세대 번호 · 값 없는 칸은 보이지 않는다.
   * 폰(≤ 760px)에서는 표가 행마다 한 묶음(`m-stack`)으로 접혀 가로로 잘리지 않는다.
   */
  import { demandTopics, desk } from '../../data/client.svelte';
  import { currentError } from '../../data/protocol';
  import type { RuntimeHealthData } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import CommandBar from '../../shell/CommandBar.svelte';
  import { serviceName } from '../../shell/processCaution';
  import { tip } from '../../shell/tooltip.svelte';
  import Term from '../../widgets/Term.svelte';
  import DataTab from './DataTab.svelte';
  import { age, boardSummary, jobRows, ledgerFacts, processRows, serviceFacts, timeRows, uptime } from './status';

  let { d }: { d: RuntimeHealthData } = $props();

  $effect(() => demandTopics('system-status-data', ['systemData']));
  const data = $derived(desk.systemData.env?.data ?? null);
  const dataError = $derived(desk.systemData.env === null && currentError(desk.systemData) !== null);

  const procs = $derived(processRows(d));
  const times = $derived(timeRows(d, data));
  const jobs = $derived(data?.jobs ? jobRows(data.jobs) : []);
  const sum = $derived(boardSummary(procs, jobs));

  const stamp = (iso: string | null) => (iso ? kstStamp(iso, now.minute) : '');
  const since = (iso: string | null) => (iso ? `${kstStamp(iso, now.minute)}${uptime(iso, now.ms) ? ` · ${uptime(iso, now.ms)}째` : ''}` : '');
  const ago = (iso: string | null) => (iso ? `${age(iso, now.ms) ?? ''} 전` : '');

  /** 안전 칸을 하나라도 적은 자식 · 주행 멈춤 · 준비 안 된 조건이 있는 자식만. */
  const detailed = $derived(
    d.services.map((s) => ({ s, facts: serviceFacts(s) })).filter(({ s, facts }) => facts.length > 0 || s.driver_stall || s.missing?.length),
  );
  const ledgers = $derived(ledgerFacts(d, now.ms));
  const active = $derived(d.packages.members.filter((m) => m.runtime_state === 'ACTIVE').length);
</script>

<p class="sum">
  <span class="dot {sum.down.length ? 'crit' : sum.total ? 'ok' : ''}" aria-hidden="true"></span>
  <span>프로세스 <b class="m">{sum.up}/{sum.total}</b> 가동</span>
  {#if sum.down.length}<span class="part wn">{sum.down.join(' · ')}</span>{/if}
  {#if jobs.length}<span class="part">배치 작업 {jobs.length}개{#if sum.jobsFailed} · <b class="wn">실패 {sum.jobsFailed}</b>{/if}{#if sum.jobsBroken} · 기록 못 읽음 {sum.jobsBroken}{/if}</span>{/if}
  {#if d.execution_mode?.mode}<span class="part">운용 {say('execMode', d.execution_mode.mode)}</span>{/if}
</p>

<section class="sec" aria-label="프로세스">
  <h2 class="sh">프로세스</h2>
  {#if procs.length === 0}<p class="blank">감독기 · 프로세스 기록을 받지 못함</p>{/if}
  <div class="tw">
    <table class="t m-stack">
      <thead><tr><th>프로세스</th><th>상태</th><th>켜진 시각</th><th class="r">마지막 기록</th><th class="r">재시작</th><th>비고</th></tr></thead>
      <tbody>
        {#each procs as p (p.key)}
          <tr>
            <td>{p.name}</td>
            <td class:ok={p.tone === 'ok'} class:wn={p.tone === 'warn' || p.tone === 'crit'} class:mu={p.tone === 'muted'}><span class="dot {p.tone}" class:blink={p.tone === 'crit'} aria-hidden="true"></span> {p.state}</td>
            <td class="m" data-l={p.since ? '켜짐' : undefined}>{since(p.since)}</td>
            <td class="r m" data-l={p.last ? '마지막 기록' : undefined} use:tip={p.last ? stamp(p.last) : null}>{ago(p.last)}</td>
            <td class="r m" data-l={p.restarts !== null ? '재시작' : undefined}>{p.restarts !== null ? `${p.restarts}회` : ''}</td>
            <td class="wrap i2">{p.note ?? ''}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
</section>

<section class="sec" aria-label="마지막 자료 시각">
  <h2 class="sh">마지막 자료 시각</h2>
  {#if dataError}<p class="blank">자료 상태를 받지 못함 — 일봉 줄은 비어 있음</p>{/if}
  <div class="tw">
    <table class="t m-stack">
      <thead><tr><th>자료</th><th>시각</th><th class="r">얼마 전</th><th>비고</th></tr></thead>
      <tbody>
        {#each times as t (t.key)}
          <tr>
            <td><span class="dot {t.tone}" aria-hidden="true"></span> {t.name}</td>
            <td class="m">{stamp(t.at)}</td>
            <td class="r m">{ago(t.at)}</td>
            <td class="wrap" class:wn={t.tone === 'warn' || t.tone === 'crit'} class:i2={t.tone !== 'warn' && t.tone !== 'crit'}>{t.note ?? ''}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
</section>

<section class="sec" aria-label="배치 작업">
  <h2 class="sh">배치 작업 마지막 실행</h2>
  {#if data === null}
    <p class="blank">{dataError ? '자료 상태를 받지 못함' : '자료 상태를 받는 중'}</p>
  {:else if !data.jobs || jobs.length === 0}
    <p class="blank">아직 실행 기록이 없음</p>
  {:else}
    <div class="tw">
      <table class="t m-stack">
        <thead><tr><th>작업</th><th>결과</th><th>시작</th><th>끝</th><th class="r">걸린 시간</th><th>비고</th></tr></thead>
        <tbody>
          {#each jobs as j (j.key)}
            <tr>
              <td>{j.name}</td>
              <td class:ok={j.tone === 'ok'} class:wn={j.tone === 'warn' || j.tone === 'crit'} class:mu={j.tone === 'muted'}><span class="dot {j.tone}" aria-hidden="true"></span> {j.state}</td>
              <td class="m" data-l={j.started_at ? '시작' : undefined}>{stamp(j.started_at)}</td>
              <td class="m" data-l={j.finished_at ? '끝' : undefined}>{stamp(j.finished_at)}</td>
              <td class="r m" data-l={j.took ? '걸림' : undefined}>{j.took ?? ''}</td>
              <td class="wrap i2">{j.note ?? ''}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

{#if detailed.length}
  <section class="sec" aria-label="안전 상태">
    <h2 class="sh">안전 상태</h2>
    <dl class="kv facts">
      {#each detailed as { s, facts } (s.state_dir + s.file)}
        <dt>{serviceName(s.service)}{#if s.lifecycle_state} <span class="mu"><Term domain="lifecycle" code={s.lifecycle_state} /></span>{/if}</dt>
        <dd>
          {#each facts as f, i (f.text)}{i > 0 ? ' · ' : ''}<span class:ok={f.tone === 'ok'} class:wn={f.tone === 'warn'} class:mu={f.tone === 'muted'}>{f.text}</span>{/each}
          {#if s.driver_stall}<span class="line wn">{s.driver_stall.stalled ? '주문 처리 멈춤' : '주문 처리 실패'} 연속 {s.driver_stall.failed_ticks}번 · {kstStamp(new Date(s.driver_stall.since_unix_ns / 1e6).toISOString(), now.ms)}부터</span>{/if}
          {#if s.missing && s.missing.length}<span class="line">준비 안 된 조건 — {#each s.missing as m, i (m.condition)}{i > 0 ? ' · ' : ''}<Term domain="readiness" code={m.condition} />{/each}</span>{/if}
        </dd>
      {/each}
    </dl>
  </section>
{/if}

<div class="cols">
  <section class="sec" aria-label="장부">
    <h2 class="sh">장부</h2>
    {#if ledgers.length}
      <ul class="facts-list">
        {#each ledgers as l, i (i)}<li><span class="dot {l.tone}" aria-hidden="true"></span> <span class:wn={l.tone === 'warn'}>{l.text}</span></li>{/each}
      </ul>
    {:else}
      <p class="blank">러너 장부 기록을 받지 못함</p>
    {/if}
  </section>

  <section class="sec" aria-label="운영 명령">
    <h2 class="sh">운영 명령</h2>
    <CommandBar scope="PLATFORM" owner="system-platform" />
  </section>
</div>

<section class="sec" aria-label="전략 패키지">
  <h2 class="sh">전략 패키지 <span class="mu">신규 진입 허용 {active}개</span></h2>
  {#if d.packages.blank_reason}<p class="blank">{d.packages.blank_reason}</p>{/if}
  <div class="tw">
    <table class="t m-stack">
      <thead><tr><th>전략</th><th>버전</th><th>상태</th></tr></thead>
      <tbody>
        {#each d.packages.members as m (m.state_dir + m.package_id)}
          <tr>
            <td class="wrap">{say('strategy', m.strategy_id)}{#if m.held}<span class="mu"> · 이전 버전 — 이 버전으로 산 보유분만 관리</span>{/if}</td>
            <td class="m" data-l={m.version ? '버전' : undefined}>{m.version ?? ''}</td>
            <td class={m.runtime_state === 'ACTIVE' ? 'ok' : 'mu'}><Term domain="deploymentState" code={m.runtime_state} /></td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
</section>

<h2 class="sh detail">자료 세부</h2>
<DataTab />

<style>
  .facts dt {
    white-space: normal;
  }
  .facts dd .line {
    display: block;
    margin-top: 2px;
    font-size: 12px;
  }
  .facts-list {
    display: grid;
    gap: 4px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: 13px;
  }
  .detail {
    margin-top: 18px;
  }
</style>
