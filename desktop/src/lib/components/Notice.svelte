<script lang="ts">
  // Notice: amber by default, red for errors.
  import type { Snippet } from "svelte";
  import alert from "$lib/icons/alert.svg";
  let { tone = "warning", children }: { tone?: "warning" | "error"; children: Snippet } = $props();
</script>

<div class="notice {tone}">
  {#if tone === "error"}
    <!-- Same design glyph, tinted red: the asset itself is amber. -->
    <span class="icon tinted" style={`--mask: url(${JSON.stringify(alert)})`} aria-hidden="true"></span>
  {:else}
    <img class="icon" src={alert} alt="" width="16" height="16" />
  {/if}
  <div class="t-caption-strong body">{@render children()}</div>
</div>

<style>
  .notice {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 10px 12px;
    border-radius: 12px;
    width: 100%;
  }
  .warning { background: var(--status-paused-bg); }
  .error { background: var(--status-offline-bg); }
  .icon {
    flex: none;
    width: 16px;
    height: 16px;
  }
  .tinted {
    background: var(--status-offline);
    mask: var(--mask) center / 16px 16px no-repeat;
    -webkit-mask: var(--mask) center / 16px 16px no-repeat;
  }
  .body {
    flex: 1 0 0;
    min-width: 0;
    color: var(--text-primary);
  }
</style>
