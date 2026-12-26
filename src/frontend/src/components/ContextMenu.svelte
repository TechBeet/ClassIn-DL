<script lang="ts">
  import { isActiveStatus } from '../lib/format';
  import type { ContextMenuState } from '../lib/types';

  interface Props {
    menu: ContextMenuState | null;
    onClose: () => void;
    onPause: (videoId: number) => void;
    onResume: (videoId: number) => void;
    onDownload: (videoId: number) => void;
    onCopyUrl: (url: string) => void;
    onRemove: (videoId: number) => void;
    onSelectAll: () => void;
    onClearSelection: () => void;
    onClearCompleted: () => void;
  }

  let {
    menu,
    onClose,
    onPause,
    onResume,
    onDownload,
    onCopyUrl,
    onRemove,
    onSelectAll,
    onClearSelection,
    onClearCompleted,
  }: Props = $props();

  function handleKeydown(event: KeyboardEvent) {
    if (event.key === 'Escape' && menu) {
      onClose();
    }
  }
</script>

<svelte:window onkeydown={handleKeydown} />

{#if menu}
  <div class="ctx-backdrop" role="presentation" onclick={onClose}></div>
  <div class="context-menu" style="top:{menu.y}px;left:{menu.x}px" role="menu">
    {#if menu.video}
      {#if isActiveStatus(menu.video.status)}
        <button
          type="button"
          class="ctx-item"
          role="menuitem"
          onclick={() => {
            if (menu?.video) onPause(menu.video.id);
            onClose();
          }}>⏸ 暂停</button
        >
      {:else if menu.video.status === 'Paused'}
        <button
          type="button"
          class="ctx-item"
          role="menuitem"
          onclick={() => {
            if (menu?.video) onResume(menu.video.id);
            onClose();
          }}>▶ 继续</button
        >
      {:else}
        <button
          type="button"
          class="ctx-item"
          role="menuitem"
          onclick={() => {
            if (menu?.video) onDownload(menu.video.id);
            onClose();
          }}>⬇ 下载</button
        >
      {/if}
      <button
        type="button"
        class="ctx-item"
        role="menuitem"
        onclick={() => {
          if (menu?.video) onCopyUrl(menu.video.url);
          onClose();
        }}>🔗 复制链接</button
      >
      <div class="ctx-sep"></div>
      <button
        type="button"
        class="ctx-item danger"
        role="menuitem"
        onclick={() => {
          if (menu?.video) onRemove(menu.video.id);
          onClose();
        }}>🗑 删除</button
      >
    {:else}
      <button type="button" class="ctx-item" role="menuitem" onclick={() => { onSelectAll(); onClose(); }}>全选</button>
      <button type="button" class="ctx-item" role="menuitem" onclick={() => { onClearSelection(); onClose(); }}>取消选中</button>
      <div class="ctx-sep"></div>
      <button type="button" class="ctx-item" role="menuitem" onclick={() => { onClearCompleted(); onClose(); }}>清除已完成</button>
    {/if}
  </div>
{/if}
