<script lang="ts">
  /**
   * 시스템 › 상태판(FIX-1025 E14) — 옛 상태 · 데이터 두 탭을 한 화면으로. 요약 한 줄 → 프로세스(감독기 · 자식마다 상태 · 기동 · 마지막 기록 ·
   * 재시작 · 실패) → 마지막 자료 시각(러너 맥박 · 시장별 일봉 저장 · 일봉 적재 작업) → 배치 작업 마지막 실행(작업 래퍼 기록) → 서비스 세부 ·
   * 장부 세대 · 운영 명령 → 전략 패키지 → 자료 세부(옛 데이터 탭). 판정은 `status.ts` — 감독기 · 러너 · 래퍼가 적은 값 그대로.
   * 글은 한국어만: 서비스 id · PID · 실패 원문 · 경로 · 해시는 보이지 않는다(E13). 회로 그림은 뺐다(E14 — 한 줄 한 프로세스가 더 빨리 읽힘).
   */
  import { demandTopics, desk } from '../../data/client.svelte';
  import { currentError } from '../../data/protocol';
  import type { RuntimeHealthData, ServiceRow } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import CommandBar from '../../shell/CommandBar.svelte';
  import { serviceName } from '../../shell/processCaution';
  import { tip } from '../../shell/tooltip.svelte';
  import Term from '../../widgets/Term.svelte';
  import DataTab from './DataTab.svelte';
  import { age, boardSummary, jobRows, processRows, timeRows, uptime } from './status';

  let { d }: { d: RuntimeHealthData } = $props();

  $effect(() => demandTopics('system-status-data', ['systemData']));
  const data = $derived(desk.systemData.env?.data ?? null);
  const dataError = $derived(desk.systemData.env === null && currentError(desk.systemData) !== null);

  const procs = $derived(processRows(d));
  const times = $derived(timeRows(d, data));
  const jobs = $derived(data?.jobs ? jobRows(data.jobs) : []);
  const sum = $derived(boardSummary(procs, jobs));

  const stamp = (iso: string | null) => (iso ? kstStamp(iso, now.minute) : '');
  const since = (iso: string | null) => (iso ? `${kstStamp(iso, now.minute)} · ${uptime(iso, now.ms) ?? ''}` : '');
  const ago = (iso: string | null) => (iso ? `${age(iso, now.ms) ?? ''} 전` : '');

  /** 장부 파일 → 화면 이름. */
  function ledger(db: string): string {
    if (db.includes('execution')) return '집행 장부';
    if (db.includes('runtime')) return '러너 장부';
    return '장부';
  }

  // ── 서비스 세부 칸(서버 참·거짓 — good = 참일 때 정상인가).
  type Flag = { label: string; value: boolean | null; good: boolean };
  function flags(s: ServiceRow): Flag[] {
    return [
      { label: '집행기 연결', value: s.execution_connected, good: true },
      { label: '증권사 잔고 일치', value: s.broker_truth_healthy, good: true },
      { label: '호스트 안전', value: s.host_safety_verified, good: true },
      { label: '시계', value: s.clock?.healthy ?? null, good: true },
      { label: '신규 위험 차단', value: s.new_risk_blocked, good: false },
      { label: '격리', value: s.fenced, good: false },
    ];
  }
  const flagTone = (f: Flag) => (f.value === null ? '' : f.value === f.good ? 'ok' : 'warn');
  const FLAG_HEADS = ['집행기 연결', '증권사 잔고 일치', '호스트 안전', '시계', '신규 위험 차단', '격리'];
  const detailed = $derived(d.services.filter((s) => flags(s).some((f) => f.value !== null) || s.driver_stall || s.missing?.length));
</script>

<p class="sum">
  <span class="dot {sum.down.length ? 'crit' : sum.total ? 'ok' : ''}" aria-hidden="true"></span>
  <span>프로세스 <b class="m">{sum.up}/{sum.total}</b> 가동</span>
  {#if sum.down.length}<span class="part wn">{sum.down.join(' · ')}</span>{/if}
  {#if data?.jobs}<span class="part">배치 작업 {jobs.length}개{#if sum.jobsFailed} · <b class="wn">실패 {sum.jobsFailed}</b>{/if}{#if sum.jobsBroken} · 기록 못 읽음 {sum.jobsBroken}{/if}</span>{/if}
  {#if d.execution_mode?.mode}<span class="part">러너 {say('execMode', d.execution_mode.mode)}</span>{/if}
</p>

<section class="sec" aria-label="프로세스">
  <h2 class="sh">프로세스</h2>
  {#if procs.length === 0}<p class="blank">러너 상태 폴더가 지정되지 않음 — 데스크가 볼 감독기 · 자식 기록이 없음</p>{/if}
  <div class="tw">
    <table class="t">
      <thead><tr><th>프로세스</th><th>상태</th><th>기동</th><th class="r">마지막 기록</th><th class="r">재시작</th><th>비고</th></tr></thead>
      <tbody>
        {#each procs as p (p.key)}
          <tr>
            <td>{p.name}</td>
            <td class:ok={p.tone === 'ok'} class:wn={p.tone === 'warn' || p.tone === 'crit'} class:mu={p.tone === 'muted'}><span class="dot {p.tone}" class:blink={p.tone === 'crit'} aria-hidden="true"></span> {p.state}</td>
            <td class="m">{since(p.since)}</td>
            <td class="r m" use:tip={p.last ? stamp(p.last) : null}>{ago(p.last)}</td>
            <td class="r m">{p.restarts ?? ''}</td>
            <td class="wrap i2">{p.note ?? ''}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
</section>

<section class="sec" aria-label="마지막 자료 시각">
  <h2 class="sh">마지막 자료 시각 <span class="mu">신선도 판정은 러너 몫 — 여기는 시각만</span></h2>
  {#if dataError}<p class="blank">자료 상태를 받지 못함 — 일봉 줄은 비어 있음</p>{/if}
  <div class="tw">
    <table class="t">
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
  {:else if !data.jobs}
    <p class="blank">이 서버 판본은 배치 작업 기록을 싣지 않음</p>
  {:else}
    {#if data.jobs.blank_reason}<p class="blank">{data.jobs.blank_reason}</p>{/if}
    {#if jobs.length}
      <div class="tw">
        <table class="t">
          <thead><tr><th>작업</th><th>결과</th><th>시작</th><th>끝</th><th class="r">걸린 시간</th><th>비고</th></tr></thead>
          <tbody>
            {#each jobs as j (j.key)}
              <tr>
                <td>{j.name}</td>
                <td class:ok={j.tone === 'ok'} class:wn={j.tone === 'warn' || j.tone === 'crit'} class:mu={j.tone === 'muted'}><span class="dot {j.tone}" aria-hidden="true"></span> {j.state}</td>
                <td class="m">{stamp(j.started_at)}</td>
                <td class="m">{stamp(j.finished_at)}</td>
                <td class="r m">{j.took ?? ''}</td>
                <td class="wrap i2">{j.note ?? ''}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  {/if}
</section>

{#if detailed.length}
  <section class="sec" aria-label="서비스 세부">
    <h2 class="sh">서비스 세부 <span class="mu">각 자식이 스스로 적은 상태</span></h2>
    <div class="tw">
      <table class="t">
        <thead>
          <tr><th>프로세스</th><th>수명 단계</th>{#each FLAG_HEADS as h (h)}<th>{h}</th>{/each}</tr>
        </thead>
        <tbody>
          {#each detailed as s (s.state_dir + s.file)}
            <tr>
              <td>{serviceName(s.service)}</td>
              <td><Term domain="lifecycle" code={s.lifecycle_state} empty="값 없음" /></td>
              {#each flags(s) as f (f.label)}
                <td><span class="dot {flagTone(f)}" aria-hidden="true"></span> <span class:mu={f.value === null}>{f.value === null ? '값 없음' : f.value ? '예' : '아니오'}</span></td>
              {/each}
            </tr>
            {#if s.driver_stall}
              <tr class="sub" class:crit={s.driver_stall.stalled}><td colspan={2 + FLAG_HEADS.length} class="wrap"><span class="dot {s.driver_stall.stalled ? 'crit' : 'warn'}" aria-hidden="true"></span> {s.driver_stall.stalled ? '주행 멈춤' : '주행 실패'} 연속 {s.driver_stall.failed_ticks}틱 · {kstStamp(new Date(s.driver_stall.since_unix_ns / 1e6).toISOString(), now.ms)}부터</td></tr>
            {/if}
            {#if s.missing && s.missing.length}
              <tr class="sub"><td colspan={2 + FLAG_HEADS.length} class="wrap">준비 안 된 조건 — {#each s.missing as m, i (m.condition)}{i > 0 ? ' · ' : ''}<Term domain="readiness" code={m.condition} /> <span class="mu">(<Term domain="readiness" code={m.reason} />)</span>{/each}</td></tr>
            {/if}
          {/each}
        </tbody>
      </table>
    </div>
  </section>
{/if}

<div class="cols">
  <section class="sec" aria-label="장부 · 시계">
    <h2 class="sh">장부 · 시계</h2>
    <dl class="kv">
      {#each d.leases as l (l.state_dir + l.db)}
        <dt>쓰기 임대</dt>
        <dd class="tn">{ledger(l.db)} · {serviceName(l.writer)}{#if l.heartbeat_at} · 갱신 {age(l.heartbeat_at, now.ms)} 전{/if}{#if l.acquired_at} · 획득 {kstStamp(l.acquired_at, now.ms)}{/if}</dd>
      {/each}
      {#each d.generations as g (g.state_dir + g.db)}
        <dt>장부 세대</dt>
        <dd class="tn"><span class:wn={g.status !== 'OK'}>{ledger(g.db)} {g.generation ?? '값 없음'}/{g.expected_generation}</span> · <Term domain="status" code={g.status} />{#if g.blank_reason}<span class="why">{g.blank_reason}</span>{/if}</dd>
      {/each}
      {#each d.services.filter((s) => s.clock !== null) as s (s.state_dir + s.file)}
        <dt>시계</dt>
        <dd class="tn">{serviceName(s.service)} <span class:wn={s.clock?.healthy === false}><Term domain="clock" code={s.clock?.status ?? null} empty="상태 없음" /></span>{#if s.clock?.offset_ns !== null && s.clock?.offset_ns !== undefined} · 차 {(s.clock.offset_ns / 1e6).toFixed(3)}ms{/if}{#if s.clock?.sync_fault} · <span class="wn">시각 동기화 실패 기록 있음</span>{/if}</dd>
      {/each}
      {#if !d.leases.length && !d.generations.length}<dt>장부</dt><dd class="mu">러너 장부 기록 없음</dd>{/if}
    </dl>
  </section>

  <section class="sec" aria-label="운영 명령">
    <h2 class="sh">운영 명령 <span class="mu">플랫폼</span></h2>
    <CommandBar scope="PLATFORM" owner="system-platform" />
  </section>
</div>

<section class="sec" aria-label="전략 패키지">
  <h2 class="sh">전략 패키지 <span class="mu">활성 {d.packages.members.filter((m) => m.runtime_state === 'ACTIVE').length}{#if d.packages.active_revision !== null} · 배포 세트 개정 {d.packages.active_revision}{/if}</span></h2>
  {#if d.packages.blank_reason}<p class="blank">{d.packages.blank_reason}</p>{/if}
  <div class="tw">
    <table class="t">
      <thead><tr><th>패키지</th><th>버전</th><th>상태</th></tr></thead>
      <tbody>
        {#each d.packages.members as m (m.state_dir + m.package_id)}
          <tr>
            <td>{say('strategy', m.strategy_id)}{#if m.held}<span class="mu"> · 이전 버전 — 이 버전으로 산 보유분만 관리, 신규 진입 없음</span>{/if}</td>
            <td class="m">{m.version ?? '값 없음 — 배포 기록에 버전이 없음'}</td>
            <td class={m.runtime_state === 'ACTIVE' ? 'ok' : ''}><Term domain="deploymentState" code={m.runtime_state} /></td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
</section>

<h2 class="sh detail">자료 세부</h2>
<DataTab />

<style>
  .tn {
    font-variant-numeric: tabular-nums;
  }
  .why {
    display: block;
    font-family: var(--f-sans);
    font-size: 12px;
    color: var(--ink3);
    white-space: normal;
  }
  .t tr.sub td {
    border-top: 0;
    padding-top: 0;
    font-size: 12px;
    color: var(--ink2);
  }
  .t tr.sub.crit td {
    color: var(--crit, var(--up));
  }
  .detail {
    margin-top: 18px;
  }
</style>
