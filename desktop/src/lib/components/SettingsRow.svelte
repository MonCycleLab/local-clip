<script lang="ts">
  // SettingsRow: label, then a value and/or chevron, or a
  // switch (passed as children).
  import type { Snippet } from "svelte";
  import chevron from "$lib/icons/chevron-right.svg";
  let { label, value, chevron: showChevron = false, onclick, children }: {
    label: string;
    value?: string;
    chevron?: boolean;
    onclick?: () => void;
    children?: Snippet;
  } = $props();
</script>

{#if onclick}
  <button type="button" class="row" class:text-only={!showChevron && !children} {onclick}>
    <span class="t-body label">{label}</span>
    <span class="spacer"></span>
    {#if value !== undefined}<span class="t-body value">{value}</span>{/if}
    {#if showChevron}<img class="icon" src={chevron} alt="" width="18" height="18" />{/if}
  </button>
{:else}
  <div class="row" class:text-only={!showChevron && !children}>
    <span class="t-body label">{label}</span>
    <span class="spacer"></span>
    {#if value !== undefined}<span class="t-body value">{value}</span>{/if}
    {@render children?.()}
  </div>
{/if}

<style>
  .row {
    display: flex;
    align-items: center;
    gap: 12px;
    height: 52px;
    width: 100%;
    padding: 0 12px 0 16px;
    text-align: left;
  }
  .row.text-only { padding: 0 16px; }
  button.row:hover { background: var(--bg-subtle); }
  .label {
    color: var(--text-primary);
    white-space: nowrap;
  }
  .spacer { flex: 1 0 0; }
  .value {
    color: var(--text-secondary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 160px;
  }
</style>
