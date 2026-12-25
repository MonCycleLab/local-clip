<script lang="ts">
  // PlatformAvatar: 36 px in rows, 44 px in the stop-syncing
  // dialog. Unknown platforms (old devices, CLI) use the monitor glyph on a
  // neutral tile.
  import mac from "$lib/icons/platform-macos.svg";
  import win from "$lib/icons/platform-windows.svg";
  import win24 from "$lib/icons/platform-windows-24.svg";
  import android from "$lib/icons/platform-android.svg";
  import ios from "$lib/icons/platform-ios.svg";
  import type { Platform } from "$lib/ui";
  let { platform, size = 36 }: { platform: Platform; size?: 36 | 44 } = $props();
  const known = ["macos", "windows", "android", "ios"];
  const kind = $derived(known.includes(platform) ? platform : "other");
  const src = $derived(
    kind === "macos" ? mac : kind === "android" ? android : kind === "ios" ? ios : size === 44 ? win24 : win,
  );
  const icon = $derived(size === 44 ? 24.444 : 20);
</script>

<div class="avatar {kind}" style:width="{size}px" style:height="{size}px" style:border-radius="{size === 44 ? 14.667 : 12}px">
  <img class="icon" {src} alt="" width={icon} height={icon} />
</div>

<style>
  .avatar {
    display: flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }
  .macos { background: var(--platform-macos-bg); }
  .windows { background: var(--platform-windows-bg); }
  .android { background: var(--platform-android-bg); }
  .ios { background: var(--platform-ios-bg); }
  .other { background: var(--bg-subtle); }
</style>
