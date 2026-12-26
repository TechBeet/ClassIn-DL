<script lang="ts">
  interface Props {
    logs: string[];
  }

  let { logs }: Props = $props();
  let contentEl = $state<HTMLDivElement | null>(null);

  $effect(() => {
    if (logs.length > 0 && contentEl) {
      contentEl.scrollTop = contentEl.scrollHeight;
    }
  });
</script>

<div class="logs-section">
  <div class="logs-header">
    <h3>日志与输出</h3>
    <div class="tab-controls">
      <button type="button" class="tab-btn active">解析日志</button>
    </div>
  </div>
  <div class="log-content" bind:this={contentEl}>
    {#each logs as log, index (index)}
      <div class="log-line">{log}</div>
    {/each}
  </div>
</div>
