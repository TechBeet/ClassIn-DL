<script lang="ts">
  import { formatSpeed } from '../lib/format';

  interface Props {
    statusText: string;
    parseProgress: number;
    overallSpeed: number;
    doneCount: number;
    totalCount: number;
  }

  let { statusText, parseProgress, overallSpeed, doneCount, totalCount }: Props = $props();
</script>

<div class="status-footer">
  <div class="footer-left">
    <span>解析状态：</span>
    <div class="footer-progress"><div class="footer-bar" style="width:{parseProgress}%"></div></div>
    <span>{statusText}</span>
  </div>
  <div class="footer-right">
    <span>总速度：</span>
    <span class="speed-value">{formatSpeed(overallSpeed)}</span>
    <span>已完成：</span>
    <span class="completed-count">{doneCount}/{totalCount}</span>
  </div>
</div>
