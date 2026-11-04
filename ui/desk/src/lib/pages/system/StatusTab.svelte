<script lang="ts">
  /**
   * 시스템 › 상태판(FIX-1025 E14) — 옛 상태 · 데이터 두 탭을 한 화면으로. 요약 한 줄 → 프로세스(감독기 · 자식마다 상태 · 켜진 시각 ·
   * 마지막 기록 · 재시작) → 마지막 자료 시각(러너 맥박 · 시장별 일봉 저장 · 일봉 적재 작업) → 배치 작업 마지막 실행(작업 래퍼 기록) →
   * 서비스 안전 칸 · 장부 · 운영 명령 → 전략 패키지 → 자료 세부(옛 데이터 탭). 판정은 `status.ts` — 감독기 · 러너 · 래퍼가 적은 값 그대로.
   * 글은 한국어만(2026-10-26 정민님 폰 점검): 서비스 id · PID · 실패 원문 · 경로 · 해시 · 세대 번호 · 값 없는 칸은 보이지 않는다.
   * 폰(≤ 760px, 정민님 10-26 "모바일은 … 조밀조밀 보여줄 필요가 없을거같다"): 요약 줄 아래 큰 줄 여섯(`PhoneRow` — 프로세스 · 마지막 자료 ·
   * 배치 작업 · 안전 · 장부 · 전략 패키지 · 자료 세부, 오른쪽 숫자 하나) → 누르면 아래 시트에 데스크와 같은 표 · 목록. 운영 명령은 그 자리에.
   * 10-27 폰 문법(정민님 "저런느낌좋아"): 첫 줄과 같은 말을 되풀이하던 요약 줄(프로세스 7/7 가동) 대신 구획 머리(`PhoneHead`) 셋 —
   * 가동(오른쪽 = 운용 방식) · 운영 명령 · 전략 · 자료.
   */
  import { demandTopics, desk } from '../../data/client.svelte';
  import { currentError } from '../../data/protocol';
  import type { RuntimeHealthData } from '../../data/runtime';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import CommandBar from '../../shell/CommandBar.svelte';
  import { serviceName } from '../../shell/processCaution';
  import Sheet from '../../shell/Sheet.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import PhoneHead from '../../widgets/PhoneHead.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import Term from '../../widgets/Term.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import AiSpendLine from './AiSpendLine.svelte';
  import DataTab from './DataTab.svelte';
  import { age, boardSummary, jobRows, ledgerFacts, processRows, serviceFacts, timeRows, uptime } from './status';
  import { systemWords } from './words';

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
    d.services.map((s) => ({ s, facts: serviceFacts(s, now.ms) })).filter(({ s, facts }) => facts.length > 0 || s.driver_stall || s.missing?.length),
  );
  const ledgers = $derived(ledgerFacts(d, now.ms));
  const active = $derived(d.packages.members.filter((m) => m.runtime_state === 'ACTIVE').length);

  // ── 폰: 큰 줄 · 시트 ──
  const phone = $derived(viewport.narrow);
  type Card = 'proc' | 'time' | 'job' | 'safe' | 'pkg' | 'data';
  const CARD_TITLE: Record<Card, string> = { proc: '프로세스', time: '마지막 자료 시각', job: '배치 작업 마지막 실행', safe: '안전 상태 · 장부', pkg: '전략 패키지', data: '자료 세부' };
  let card = $state<Card | null>(null);
  let cardOpen = $state(false);
  function openCard(c: Card) {
    card = c;
    cardOpen = true;
  }
  const beat = $derived(times.find((t) => t.key.startsWith('hb')) ?? null);
  const timeWarn = $derived(times.filter((t) => t.tone === 'warn' || t.tone === 'crit'));
  /** 안전 · 장부의 주의 사실(서버 참·거짓을 옮긴 말 그대로 — 셈만). */
  const safeWarn = $derived([
    ...detailed.flatMap(({ s, facts }) => [
      ...facts.filter((f) => f.tone === 'warn').map((f) => `${serviceName(s.service)} ${f.text}`),
      ...(s.driver_stall ? [`${serviceName(s.service)} ${s.driver_stall.stalled ? '주문 처리 멈춤' : '주문 처리 실패'}`] : []),
      ...(s.missing?.length ? [`${serviceName(s.service)} 준비 안 된 조건 ${s.missing.length}`] : []),
    ]),
    ...ledgers.filter((l) => l.tone === 'warn').map((l) => l.text),
  ]);
  const pkgWhy = $derived(systemWords(d.packages.blank_reason));
  /** 표의 비고 칸 — 폰에서만 개발 이름을 말로(데스크는 받은 그대로). */
  const note = (t: string | null | undefined) => (phone && t ? systemWords(t).text : (t ?? ''));
</script>

{#snippet procTable()}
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
            <td class="wrap i2">{note(p.note)}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{/snippet}

{#snippet timeTable()}
  <div class="tw">
    <table class="t m-stack">
      <thead><tr><th>자료</th><th>시각</th><th class="r">얼마 전</th><th>비고</th></tr></thead>
      <tbody>
        {#each times as t (t.key)}
          <tr>
            <td><span class="dot {t.tone}" aria-hidden="true"></span> {t.name}</td>
            <td class="m">{stamp(t.at)}</td>
            <td class="r m">{ago(t.at)}</td>
            <td class="wrap" class:wn={t.tone === 'warn' || t.tone === 'crit'} class:i2={t.tone !== 'warn' && t.tone !== 'crit'}>{note(t.note)}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{/snippet}

{#snippet jobBody()}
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
              <td class="wrap i2">{note(j.note)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
{/snippet}

{#snippet safeList()}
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
{/snippet}

{#snippet ledgerList()}
  {#if ledgers.length}
    <ul class="facts-list">
      {#each ledgers as l, i (i)}<li><span class="dot {l.tone}" aria-hidden="true"></span> <span class:wn={l.tone === 'warn'}>{l.text}</span></li>{/each}
    </ul>
  {:else}
    <p class="blank">러너 장부 기록을 받지 못함</p>
  {/if}
{/snippet}

{#snippet pkgTable()}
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
{/snippet}

{#snippet cardHead()}<h2 class="sheet-h">{card ? CARD_TITLE[card] : ''}</h2>{/snippet}

{#if !phone}
<p class="sum">
  <span class="dot {sum.down.length ? 'crit' : sum.total ? 'ok' : ''}" aria-hidden="true"></span>
  <span>프로세스 <b class="m">{sum.up}/{sum.total}</b> 가동</span>
  {#if sum.down.length}<span class="part wn">{sum.down.join(' · ')}</span>{/if}
  {#if jobs.length}<span class="part">배치 작업 {jobs.length}개{#if sum.jobsFailed} · <b class="wn">실패 {sum.jobsFailed}</b>{/if}{#if sum.jobsBroken} · 기록 못 읽음 {sum.jobsBroken}{/if}</span>{/if}
  {#if d.execution_mode?.mode}<span class="part">운용 {say('execMode', d.execution_mode.mode)}</span>{/if}
</p>
{/if}
<AiSpendLine />

{#if phone}
  <!-- 폰(10-27 폰 문법): 요약 줄 대신 구획 머리 셋(가동 · 운영 명령 · 전략 · 자료) — 프로세스 수 · 멈춘 것 · 배치 실패는 첫 줄들이 말하고,
       운용 방식은 머리 오른쪽에. -->
  <PhoneHead title="가동" aside={d.execution_mode?.mode ? `운용 ${say('execMode', d.execution_mode.mode)}` : null} />
  <div class="plist">
    <PhoneRow
      title="프로세스"
      line={procs.length === 0 ? '감독기 · 프로세스 기록을 받지 못함' : sum.down.length ? sum.down.join(' · ') : procs.map((p) => p.name).join(' · ')}
      value={sum.total ? `${sum.up}/${sum.total}` : null}
      note={sum.total ? '가동' : null}
      label="프로세스 자세히"
      onopen={() => openCard('proc')}
    />
    <PhoneRow
      title="마지막 자료"
      line={dataError ? '자료 상태를 받지 못함 — 일봉 줄은 비어 있음' : timeWarn.length ? `주의 — ${timeWarn.map((t) => t.name).join(' · ')}` : times.map((t) => t.name).join(' · ')}
      value={beat?.at ? ago(beat.at) : null}
      note={beat?.at ? '러너 맥박' : null}
      label="마지막 자료 시각 자세히"
      onopen={() => openCard('time')}
    />
    <PhoneRow
      title="배치 작업"
      line={data === null ? (dataError ? '자료 상태를 받지 못함' : '자료 상태를 받는 중') : jobs.length === 0 ? '아직 실행 기록이 없음' : sum.jobsFailed || sum.jobsBroken ? `실패 ${sum.jobsFailed} · 기록 못 읽음 ${sum.jobsBroken}` : '실패 없음'}
      value={jobs.length ? `${jobs.length}개` : null}
      note={jobs.length ? '마지막 실행' : null}
      label="배치 작업 자세히"
      onopen={() => openCard('job')}
    />
    <PhoneRow
      title="안전 · 장부"
      line={safeWarn.length ? safeWarn.slice(0, 3).join(' · ') : `안전 칸 ${detailed.length}곳 · 장부 ${ledgers.length}개 — 주의 없음`}
      value={`주의 ${safeWarn.length}`}
      label="안전 상태 · 장부 자세히"
      onopen={() => openCard('safe')}
    />
  </div>

  <PhoneHead title="운영 명령" />
  <CommandBar scope="PLATFORM" owner="system-platform" />

  <PhoneHead title="전략 · 자료" />
  <div class="plist">
    <div use:tip={pkgWhy.raw}>
      <PhoneRow
        title="전략 패키지"
        line={pkgWhy.text || `${d.packages.members.length}개 판`}
        value={`${active}개`}
        note="신규 진입 허용"
        label="전략 패키지 자세히"
        onopen={() => openCard('pkg')}
      />
    </div>
    <PhoneRow title="자료 세부" line="일봉 저장소 · 적재 · 시세 수집기 · 매매 권한 · 화면 자료 · 판단 입력 · 잡주 거르개 · 종목 목록" label="자료 세부 열기" onopen={() => openCard('data')} />
  </div>

  {#if card}
    <Sheet open={cardOpen} onclose={() => (cardOpen = false)} label={CARD_TITLE[card]} head={cardHead}>
      <div class="sheet-b">
        {#if card === 'proc'}
          {#if procs.length === 0}<p class="blank">감독기 · 프로세스 기록을 받지 못함</p>{/if}
          {@render procTable()}
        {:else if card === 'time'}
          {#if dataError}<p class="blank">자료 상태를 받지 못함 — 일봉 줄은 비어 있음</p>{/if}
          {@render timeTable()}
        {:else if card === 'job'}
          {@render jobBody()}
        {:else if card === 'safe'}
          {#if detailed.length}<h3 class="sh">안전 상태</h3>{@render safeList()}{/if}
          <h3 class="sh">장부</h3>
          {@render ledgerList()}
        {:else if card === 'pkg'}
          {#if d.packages.blank_reason}<p class="blank" use:tip={pkgWhy.raw}>{pkgWhy.text}</p>{/if}
          {@render pkgTable()}
        {:else}
          <DataTab />
        {/if}
      </div>
    </Sheet>
  {/if}
{:else}
<section class="sec" aria-label="프로세스">
  <h2 class="sh">프로세스</h2>
  {#if procs.length === 0}<p class="blank">감독기 · 프로세스 기록을 받지 못함</p>{/if}
  {@render procTable()}
</section>

<section class="sec" aria-label="마지막 자료 시각">
  <h2 class="sh">마지막 자료 시각</h2>
  {#if dataError}<p class="blank">자료 상태를 받지 못함 — 일봉 줄은 비어 있음</p>{/if}
  {@render timeTable()}
</section>

<section class="sec" aria-label="배치 작업">
  <h2 class="sh">배치 작업 마지막 실행</h2>
  {@render jobBody()}
</section>

{#if detailed.length}
  <section class="sec" aria-label="안전 상태">
    <h2 class="sh">안전 상태</h2>
    {@render safeList()}
  </section>
{/if}

<div class="cols">
  <section class="sec" aria-label="장부">
    <h2 class="sh">장부</h2>
    {@render ledgerList()}
  </section>

  <section class="sec" aria-label="운영 명령">
    <h2 class="sh">운영 명령</h2>
    <CommandBar scope="PLATFORM" owner="system-platform" />
  </section>
</div>

<section class="sec" aria-label="전략 패키지">
  <h2 class="sh">전략 패키지 <span class="mu">신규 진입 허용 {active}개</span></h2>
  {#if d.packages.blank_reason}<p class="blank">{d.packages.blank_reason}</p>{/if}
  {@render pkgTable()}
</section>

<h2 class="sh detail">자료 세부</h2>
<DataTab />
{/if}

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
  .plist {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
  }
  .sheet-h {
    margin: 0;
    padding: 0 4px 4px;
    font-size: 18px;
    font-weight: 700;
    color: var(--ink);
  }
  .sheet-b {
    padding: 0 16px 24px;
  }
  .sheet-b .sh {
    margin-top: 12px;
  }
  @media (max-width: 760px) {
    /* 시트 안 안전 상태: 이름 한 줄(그 아래 단계) → 사실 줄. 두 칸 나란히는 폰에서 값 칸이 너무 좁다. */
    .facts {
      grid-template-columns: minmax(0, 1fr);
      gap: 2px;
    }
    .facts dt {
      padding-top: 10px;
      color: var(--ink);
      font-weight: 600;
    }
    .facts dt .mu {
      display: block;
      font-weight: 400;
    }
    .facts dd .line {
      font-size: 13px;
    }
    .facts-list {
      gap: 8px;
      font-size: 14px;
    }
  }
</style>
