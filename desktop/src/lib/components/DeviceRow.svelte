<script lang="ts">
  // DeviceRow with the hover "…" menu of the design:
  // only on other devices, one item, Stop syncing.
  import PlatformAvatar from "./PlatformAvatar.svelte";
  import Dot from "./Dot.svelte";
  import IconButton from "./IconButton.svelte";
  import more from "$lib/icons/more.svg";
  import xIcon from "$lib/icons/x-offline.svg";
  import { deviceSubtitle, type Device } from "$lib/ui";
  let { device, onstop }: { device: Device; onstop?: (d: Device) => void } = $props();
  let menu = $state(false);
</script>

<svelte:window onclick={() => (menu = false)} />

<div class="row" class:menu-open={menu}>
  <PlatformAvatar platform={device.platform} />
  <div class="text">
    <div class="name-row">
      <p class="t-body-strong name">{device.name}</p>
      {#if device.is_self}<span class="badge t-caption-strong">This device</span>{/if}
    </div>
    <p class="t-caption sub">{deviceSubtitle(device)}</p>
  </div>
  {#if !device.is_self && onstop}
    <div class="more">
      <IconButton
        icon={more}
        label="More"
        active={menu}
        onclick={(e) => {
          e.stopPropagation();
          menu = !menu;
        }}
      />
      {#if menu}
        <div class="menu" role="menu">
          <button
            type="button"
            role="menuitem"
            class="item t-body-strong"
            onclick={() => {
              menu = false;
              onstop(device);
            }}><img class="icon" src={xIcon} alt="" width="16" height="16" />Stop syncing</button
          >
        </div>
      {/if}
    </div>
  {/if}
  <span class="dot"><Dot tone={device.needs_update ? "paused" : "online"} /></span>
</div>

<style>
  .row {
    position: relative;
    display: flex;
    align-items: center;
    gap: var(--space-12);
    padding: var(--space-8);
    border-radius: var(--radius-md);
  }
  .text {
    flex: 1 0 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
    overflow: hidden;
  }
  .name-row {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }
  .name {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .badge {
    flex-shrink: 0;
    padding: var(--space-2) var(--space-6);
    border-radius: var(--radius-xs);
    background: var(--bg-brand-subtle);
    color: var(--text-brand);
  }
  .sub {
    color: var(--text-secondary);
    white-space: nowrap;
  }
  /* Hover: the row tints and "…" replaces the dot. */
  .more { display: none; position: relative; }
  .row:hover,
  .row.menu-open { background: var(--bg-canvas); }
  .row:hover .more,
  .row.menu-open .more { display: block; }
  .row:hover .more ~ .dot,
  .row.menu-open .more ~ .dot { display: none; }
  .more :global(.ib) { background: var(--bg-subtle); }
  .menu {
    position: absolute;
    right: 0;
    top: 36px;
    z-index: 10;
    padding: 6px;
    border-radius: 12px;
    background: var(--bg-surface);
    border: 1px solid var(--border-default);
    box-shadow: var(--elevation-popover);
  }
  .item {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 14px 8px 10px;
    border-radius: 8px;
    color: var(--status-offline);
    background: var(--status-offline-bg);
    white-space: nowrap;
  }
</style>
