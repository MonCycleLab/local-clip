<script lang="ts">
  // StatusPill.
  import Dot from "./Dot.svelte";
  import { pillLabel, type Status } from "$lib/ui";
  let { status }: { status: Status } = $props();
  const tone = $derived(
    status === "syncing" ? "online" : status === "paused" ? "paused" : status === "no_network" || status === "error" ? "offline" : "waiting",
  );
</script>

<div class="pill {tone}">
  <Dot {tone} />
  <span class="t-caption-strong">{pillLabel(status)}</span>
</div>

<style>
  .pill {
    display: flex;
    align-items: center;
    gap: var(--space-6);
    padding: var(--space-4) var(--space-8);
    border-radius: var(--radius-full);
    white-space: nowrap;
    flex-shrink: 0;
  }
  .online { background: var(--status-syncing-bg); color: var(--status-syncing); }
  .paused { background: var(--status-paused-bg); color: var(--status-paused); }
  .offline { background: var(--status-offline-bg); color: var(--status-offline); }
  .waiting { background: var(--bg-subtle); color: var(--text-secondary); }
</style>
