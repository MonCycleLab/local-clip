<script lang="ts">
  // Button. M on the desktop panel, L for the Empty state's
  // main action. "danger" is the red Stop syncing.
  import type { Snippet } from "svelte";
  let {
    variant = "primary",
    size = "M",
    full = false,
    disabled = false,
    onclick,
    children,
  }: {
    variant?: "primary" | "secondary" | "danger" | "text";
    size?: "M" | "L";
    full?: boolean;
    disabled?: boolean;
    onclick?: () => void;
    children: Snippet;
  } = $props();
</script>

<button type="button" class="btn {variant} {size}" class:full {disabled} {onclick}>{@render children()}</button>

<style>
  .btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: var(--space-6);
    white-space: nowrap;
    flex-shrink: 0;
  }
  .M {
    padding: var(--space-8) var(--space-12);
    border-radius: var(--radius-sm);
    font: 500 14px/20px var(--font-sans);
  }
  .L {
    gap: var(--space-8);
    padding: var(--space-16) var(--space-20);
    border-radius: var(--radius-md);
    font: 600 15px/20px var(--font-sans);
    letter-spacing: -0.005em;
  }
  .full { width: 100%; flex: 1 0 0; min-width: 0; }
  .primary { background: var(--brand-primary); color: var(--text-on-brand); }
  .primary:active { background: var(--brand-primary-pressed); }
  .secondary { background: var(--bg-surface); color: var(--text-primary); border: 1px solid var(--border-strong); }
  .secondary.M { padding: calc(var(--space-8) - 1px) calc(var(--space-12) - 1px); }
  .danger { background: var(--status-offline); color: var(--text-on-brand); }
  .text { color: var(--text-secondary); }
  .btn:disabled { opacity: 0.5; }
</style>
