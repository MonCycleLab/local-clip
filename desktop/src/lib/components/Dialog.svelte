<script lang="ts">
  // In-panel dialog over a scrim.
  import type { Snippet } from "svelte";
  let { onclose, children }: { onclose: () => void; children: Snippet } = $props();
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && (e.stopPropagation(), onclose())} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="scrim" onclick={onclose}>
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="dialog" role="dialog" aria-modal="true" tabindex="-1" onclick={(e) => e.stopPropagation()}>
    {@render children()}
  </div>
</div>

<style>
  .scrim {
    position: fixed;
    inset: 0;
    z-index: 20;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 0 12px;
    background: #0e1a2466;
  }
  .dialog {
    width: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 14px;
    padding: 20px 16px 16px;
    border-radius: 16px;
    background: var(--bg-surface);
    box-shadow: var(--elevation-popover);
    text-align: center;
  }
  .dialog :global(.dialog-title) {
    font: 600 15px/20px var(--font-sans);
    letter-spacing: -0.005em;
    color: var(--text-primary);
    width: 100%;
  }
  .dialog :global(.dialog-body) {
    font: 400 12px/16px var(--font-sans);
    color: var(--text-secondary);
    width: 100%;
  }
  .dialog :global(.dialog-actions) {
    display: flex;
    gap: 8px;
    width: 100%;
  }
</style>
