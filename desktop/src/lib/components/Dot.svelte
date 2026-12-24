<script lang="ts">
  // 8 px status dot. Filled for online / paused / offline, hollow while
  // waiting.
  let { tone = "online" }: { tone?: "online" | "paused" | "offline" | "waiting" } = $props();
</script>

<span class="dot {tone}"></span>

<style>
  .dot {
    display: block;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    flex-shrink: 0;
  }
  .online { background: var(--status-syncing); }
  .paused { background: var(--status-paused); }
  .offline { background: var(--status-offline); }
  .waiting { border: 1.5px solid currentColor; opacity: 0.7; }
</style>
