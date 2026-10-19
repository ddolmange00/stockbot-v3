<script lang="ts">
  /**
   * 시스템 — plan/UI.md §5.6 · TERDIEN 시안 Sys*(10-19). 하위 탭: 상태(회로 + 램프 · `ui.runtime_health.v1`) · 데이터(§20 `ui.data_health.v1`)
   * · 요청·알림(조치 요청 P-12 · 러너 경보 · 셸 경보) · 로그(§20 `ui.log_tail.v1`) · 계약 공백(화면이 등록한 목록).
   * 램프 색은 서버 값의 참·거짓에 붙는 표시일 뿐이다(판정은 러너·감독기 문서가 한다). 모르는 값은 회색 + 사유.
   */
  import { demandTopics, desk } from '../../data/client.svelte';
  import { tabPath } from '../../nav';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import PageFrame from '../PageFrame.svelte';
  import Placeholder from '../Placeholder.svelte';
  import DataTab from './DataTab.svelte';
  import GapsTab from './GapsTab.svelte';
  import LogsTab from './LogsTab.svelte';
  import RequestsTab from './RequestsTab.svelte';
  import { SYSTEM } from './spec';
  import StatusTab from './StatusTab.svelte';
  import './system.css';

  let { tab }: { tab: string } = $props();

  const wired = $derived(tab === 'status' || tab === 'requests');
  $effect(() => (wired ? demandTopics('system-page', ['runtimeSystem']) : undefined));
  const topic = $derived(desk.runtimeSystem);
  const spec = $derived(SYSTEM[tab]);
</script>

<PageFrame page="system" {tab} tabHref={(t) => tabPath('system', t)}>
  <div class="sys">
    {#if tab === 'data'}
      <DataTab />
    {:else if tab === 'logs'}
      <LogsTab />
    {:else if tab === 'gaps'}
      <GapsTab />
    {:else if !wired}
      <Placeholder {spec} />
    {:else}
      <TopicBody state={topic} topic="runtimeSystem">
        {#snippet skeleton()}<SkLines lines={10} />{/snippet}
        {#snippet children(env)}
          {#if tab === 'status'}
            <StatusTab d={env.data} />
          {:else}
            <RequestsTab d={env.data} />
          {/if}
        {/snippet}
      </TopicBody>
    {/if}
  </div>
</PageFrame>
