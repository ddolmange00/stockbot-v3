<script lang="ts">
  /**
   * 시스템 · 로그 — plan/UI.md §5.6 · §20 `ui.log_tail.v1`. 로그 파일이 바뀌면 서버가 끝부분(최근 200줄 · 끝 64KB)을 다시 읽어 게시하고
   * WS invalidate 로 알린다(옛 `/api/dev/logs` 조회·폴링 대신). 비밀 이름 뒤 값은 서버가 가린 채로 온다.
   * 화면이 하는 일: 프로세스 선택 · 글자 검색(보이는 줄 거르기) · 오류 줄 강조(글자 모양) · 자동 스크롤 멈춤 토글.
   */
  import { demandTopics, desk } from '../../data/client.svelte';
  import { ago, kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Term from '../../widgets/Term.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import Section from '../auto/Section.svelte';

  $effect(() => demandTopics('system-logs', ['systemLogs']));
  const topic = $derived(desk.systemLogs);

  let selected = $state<string | null>(null);
  let query = $state('');
  let follow = $state(true);
  let box = $state<HTMLElement | null>(null);

  /** 오류로 보이는 줄(글자 모양만 — 판정 아님). */
  const ERRORISH = /\b(ERROR|CRITICAL|FATAL|Traceback|panicked|exit=[1-9])/;

  $effect(() => {
    // 새 줄이 오면 맨 아래로(따라가기가 켜져 있을 때만).
    void topic.env?.snapshot_id;
    void selected;
    if (follow && box) box.scrollTop = box.scrollHeight;
  });
</script>

<TopicBody state={topic} topic="systemLogs">
  {#snippet skeleton()}<SkLines lines={14} />{/snippet}
  {#snippet children(env)}
    {@const d = env.data}
    {@const current = d.logs.find((l) => l.id === selected) ?? d.logs.find((l) => l.status === 'OK') ?? d.logs[0] ?? null}
    <div class="page">
      <div class="chips" role="group" aria-label="프로세스">
        {#each d.logs as l (l.id)}
          <button type="button" class="chip" class:off={l.status !== 'OK'} aria-pressed={current?.id === l.id} onclick={() => (selected = l.id)}>{l.label}</button>
        {/each}
      </div>
      {#if current}
        {@const lines = (current.lines ?? []).filter((line) => !query || line.toLowerCase().includes(query.toLowerCase()))}
        <Section
          id="sys-log"
          eyebrow="LOG"
          title={current.label}
          meta={{ tone: current.status === 'OK' ? 'muted' : 'warn', text: current.modified_at ? `수정 ${kstStamp(current.modified_at, now.ms)} (${ago(current.modified_at, now.ms)})` : current.status }}
        >
          <p class="dim"><span class="mono">{current.path}</span> · <Term domain="status" code={current.status} />{#if current.bytes !== null} · {current.bytes.toLocaleString('ko-KR')}B{/if}{#if current.from_offset} · 끝부분만(시작 오프셋 {current.from_offset.toLocaleString('ko-KR')}B){/if} · 최근 {d.line_cap}줄 · {d.masking}</p>
          {#if current.lines === null}
            <p class="blank">{current.blank_reason ?? '로그를 읽지 못함'}</p>
          {:else}
            <div class="tools">
              <input type="search" placeholder="로그 안에서 찾기" aria-label="로그 안에서 찾기" bind:value={query} />
              <label><input type="checkbox" bind:checked={follow} /> 맨 아래 따라가기</label>
              <span class="dim">{lines.length}줄</span>
            </div>
            <!-- 스크롤되는 로그 영역은 키보드로도 굴릴 수 있어야 한다(포커스 가능). -->
            <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
            <div class="tail mono" bind:this={box} tabindex="0" role="log" aria-label="{current.label} 로그">
              {#each lines as line, i (i)}<div class="ln" class:err={ERRORISH.test(line)}>{line}</div>{/each}
              {#if lines.length === 0}<div class="dim">맞는 줄 없음</div>{/if}
            </div>
          {/if}
        </Section>
      {/if}
      {#each d.gaps as g (g.field)}<ContractGap field={g.field === 'rust_logs' ? 'Rust 서비스 로그' : g.field} reason={g.reason} compact />{/each}
    </div>
  {/snippet}
</TopicBody>

<style>
  .page {
    display: grid;
    gap: var(--sp-16, 16px);
    min-width: 0;
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .chip {
    font-size: var(--fs-13);
    color: var(--ink2);
    background: none;
    border: 1px solid var(--line);
    border-radius: 999px;
    padding: 3px 11px;
    cursor: pointer;
  }

  .chip.off {
    color: var(--ink3);
  }

  .chip[aria-pressed='true'] {
    color: var(--ink);
    border-color: var(--ink2);
  }

  .dim,
  .blank {
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .tools {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 16px;
    margin: 8px 0;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .tools input[type='search'] {
    min-width: 220px;
    font: inherit;
    color: var(--ink);
    background: none;
    border: 0;
    border-bottom: 1px solid var(--line);
    padding: 3px 0;
  }

  .tail {
    max-height: 60vh;
    overflow: auto;
    font-size: var(--fs-12);
    line-height: 1.55;
    color: var(--ink2);
    border-top: 1px solid var(--line);
    padding-top: 8px;
  }

  .ln {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .ln.err {
    color: var(--warn);
  }
</style>
