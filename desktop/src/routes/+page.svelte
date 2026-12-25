<script lang="ts">
  // The panel:
  // Joined / Empty, No network as a status, Settings, and the group dialogs.
  // All state lives in Rust (plan §5.6): get_state on mount, then the
  // localclip://state snapshots. The window's height follows the content.
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";

  import Logo from "$lib/components/Logo.svelte";
  import StatusPill from "$lib/components/StatusPill.svelte";
  import IconButton from "$lib/components/IconButton.svelte";
  import Switch from "$lib/components/Switch.svelte";
  import Dot from "$lib/components/Dot.svelte";
  import DeviceRow from "$lib/components/DeviceRow.svelte";
  import ClipItem from "$lib/components/ClipItem.svelte";
  import CodeInput from "$lib/components/CodeInput.svelte";
  import Button from "$lib/components/Button.svelte";
  import Notice from "$lib/components/Notice.svelte";
  import SettingsRow from "$lib/components/SettingsRow.svelte";
  import Dialog from "$lib/components/Dialog.svelte";
  import Toast from "$lib/components/Toast.svelte";
  import PlatformAvatar from "$lib/components/PlatformAvatar.svelte";

  import settingsIcon from "$lib/icons/settings.svg";
  import powerIcon from "$lib/icons/power.svg";
  import power16 from "$lib/icons/power-16.svg";
  import backIcon from "$lib/icons/back.svg";
  import copyInverse from "$lib/icons/copy-inverse.svg";
  import plusIcon from "$lib/icons/plus.svg";
  import ringOuter from "$lib/icons/hero-ring-outer.svg";
  import ringInner from "$lib/icons/hero-ring-inner.svg";
  import alert18 from "$lib/icons/alert-18.svg";

  import { formatCode, joinError, syncLine, thisMachine, type Device, type RecentItem, type UiState } from "$lib/ui";

  let ui = $state<UiState | null>(null);
  let view = $state<"main" | "settings">("main");
  let dialog = $state<null | { kind: "stop"; device: Device } | { kind: "new-group" } | { kind: "join" }>(null);
  let now = $state(Date.now());
  let copied = $state(false);
  let busy = $state(false);
  // Empty-state and Join-another-group code entry.
  let code = $state("");
  let codeError = $state("");
  let editingName = $state(false);
  let nameDraft = $state("");
  let panel = $state<HTMLElement | undefined>();

  const joined = $derived(ui?.phase === "joined");
  const status = $derived(ui?.status ?? "starting");
  const syncOn = $derived(status !== "paused");
  const peers = $derived(ui?.devices ?? []);
  const showRecent = $derived(joined && status !== "waiting_for_devices" && (ui?.recent.length ?? 0) > 0);
  const permBlocked = $derived(ui?.clipboard_permission === "needs_allow" || ui?.clipboard_permission === "denied");
  const machine = $derived(thisMachine(ui?.device.platform ?? "macos"));

  async function call<T = void>(cmd: string, args: Record<string, unknown> = {}): Promise<T | undefined> {
    try {
      return await invoke<T>(cmd, args);
    } catch (e) {
      console.warn(cmd, e);
      throw e;
    }
  }

  async function quiet(cmd: string, args: Record<string, unknown> = {}) {
    try {
      await call(cmd, args);
    } catch {
      /* state snapshot shows the result */
    }
  }

  async function join(c: string) {
    busy = true;
    codeError = "";
    try {
      await call("join_group", { code: c });
      code = "";
      dialog = null;
      view = "main";
    } catch (e) {
      codeError = joinError(String(e));
    } finally {
      busy = false;
    }
  }

  async function createGroup(cmd: "create_group" | "start_new_group") {
    busy = true;
    try {
      await call(cmd);
      dialog = null;
      view = "main";
    } catch {
      /* banner in the snapshot */
    } finally {
      busy = false;
    }
  }

  async function stopSyncing(d: Device) {
    busy = true;
    try {
      await call("stop_syncing", { deviceId: d.id });
      dialog = null;
    } catch {
      /* keep the dialog; the device stays (persist failed) */
    } finally {
      busy = false;
    }
  }

  async function copyCode() {
    await quiet("copy_group_code");
    copied = true;
    setTimeout(() => (copied = false), 1500);
  }

  async function recopy(item: RecentItem) {
    await quiet("recopy", { itemId: item.id });
  }

  async function rename() {
    const name = nameDraft.trim();
    if (!name || name === ui?.device.name) {
      editingName = false;
      return;
    }
    try {
      await call("rename_device", { name });
      editingName = false;
    } catch {
      /* stays in edit mode */
    }
  }

  // Toasts disappear after a few seconds (and are dismissed in Rust).
  let toastTimer: ReturnType<typeof setTimeout> | undefined;
  let shownToast = 0;
  $effect(() => {
    const t = ui?.toast;
    if (t && t.id !== shownToast) {
      shownToast = t.id;
      clearTimeout(toastTimer);
      toastTimer = setTimeout(() => quiet("dismiss_toast", { id: t.id }), 4000);
    }
  });

  // Window height follows the content (§5.3).
  $effect(() => {
    if (!panel) return;
    const ro = new ResizeObserver(() => {
      if (panel) quiet("set_panel_height", { height: Math.ceil(panel.getBoundingClientRect().height) });
    });
    ro.observe(panel);
    return () => ro.disconnect();
  });

  onMount(() => {
    let unlisten: (() => void) | undefined;
    (async () => {
      ui = (await call<UiState>("get_state")) ?? null;
      unlisten = await listen<UiState>("localclip://state", (e) => (ui = e.payload));
    })();
    const tick = setInterval(() => (now = Date.now()), 30_000);
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !dialog) {
        if (view === "settings") view = "main";
        else quiet("hide_panel");
      }
    };
    window.addEventListener("keydown", onKey);
    return () => {
      unlisten?.();
      clearInterval(tick);
      window.removeEventListener("keydown", onKey);
    };
  });
</script>

<main class="panel" bind:this={panel}>
  {#if ui && view === "main"}
    <header class="header">
      <Logo />
      <p class="t-headline">LocalClip</p>
      <span class="spacer"></span>
      {#if joined}<StatusPill {status} />{/if}
      <IconButton icon={settingsIcon} label="Settings" onclick={() => (view = "settings")} />
    </header>

    {#if ui.banner}
      <div class="pad"><Notice tone={ui.banner.kind === "error" ? "error" : "warning"}>
        <span>{ui.banner.code === "node_start_failed" ? "Couldn't start sync." : ui.banner.message}</span>
        {#if ui.banner.code === "node_start_failed"}
          <button type="button" class="link" onclick={() => quiet("retry_start")}>Retry</button>
        {/if}
      </Notice></div>
    {/if}

    {#if joined}
      <section class="body">
        <div class="group-card">
          <div class="code-row">
            <div class="code">
              <p class="t-section dim">Group code</p>
              <p class="t-code-l">{formatCode(ui.group_code ?? "")}</p>
            </div>
            <button type="button" class="copy-code" aria-label="Copy group code" title={copied ? "Copied" : "Copy group code"} onclick={copyCode}>
              {#if copied}<span class="t-caption-strong">Copied</span>{:else}<img class="icon" src={copyInverse} alt="" width="20" height="20" />{/if}
            </button>
          </div>
          <div class="divider"></div>
          <div class="sync-row">
            <Dot tone={status === "syncing" ? "online" : status === "paused" ? "paused" : status === "no_network" || status === "error" ? "offline" : "waiting"} />
            <p class="t-caption-strong dim80">{syncLine(status, ui.syncing_count)}</p>
            <span class="spacer"></span>
            <p class="t-caption-strong">Sync</p>
            <Switch checked={syncOn} label="Sync" onchange={(v) => quiet("set_sync_enabled", { enabled: v })} />
          </div>
        </div>

        {#if permBlocked}
          <Notice>
            LocalClip can't read what you copy on this Mac.
            <button type="button" class="link" onclick={() => (view = "settings")}>Set up access</button>
          </Notice>
        {/if}
        {#if ui.incompatible_notice}
          <Notice>{ui.incompatible_notice}</Notice>
        {/if}
        {#if status === "waiting_for_devices" && ui.device.platform === "macos"}
          <!-- Break before "Allow LocalClip in"; same font size as the line above. -->
          <p class="t-caption hint">Not seeing your other computer?<br />Allow LocalClip in System Settings → Privacy &amp; Security → Local Network.</p>
        {:else if status === "waiting_for_devices" && ui.device.platform === "windows"}
          <!-- Windows Firewall only lets LocalClip in on Private networks. -->
          <p class="t-caption hint">Not seeing your other computer?<br />Set this network to Private in Windows Settings.</p>
        {/if}

        <div class="section">
          <div class="section-label t-section"><span>Devices</span><span class="dim60">{peers.length}</span></div>
          {#each peers as d (d.id)}
            <DeviceRow device={d} onstop={d.needs_update ? undefined : (dev) => (dialog = { kind: "stop", device: dev })} />
          {/each}
        </div>

        {#if showRecent}
          <div class="section recent">
            <div class="section-label t-section"><span>Recent</span></div>
            {#each ui.recent as item (item.id)}
              <ClipItem {item} {now} oncopy={recopy} />
            {/each}
          </div>
        {/if}
      </section>
    {:else}
      <section class="empty">
        <div class="hero">
          <img class="ring" src={ringOuter} alt="" width="136" height="136" />
          <img class="ring inner" src={ringInner} alt="" width="104" height="104" />
          <div class="hero-logo"><Logo size={64} /></div>
        </div>
        <p class="t-title">Start a group</p>
        <Button size="L" full disabled={busy} onclick={() => createGroup("create_group")}>
          <img class="icon" src={plusIcon} alt="" width="20" height="20" />New group
        </Button>
        <div class="or"><span class="line"></span><p class="t-caption">or join with a code</p><span class="line"></span></div>
        <CodeInput bind:value={code} error={!!codeError} disabled={busy} autofocus oncomplete={join} />
        {#if codeError}<p class="t-caption err">{codeError}</p>{/if}
      </section>
    {/if}

    <footer class="footer">
      <p class="t-caption dim-t">LocalClip {ui.app_version}</p>
      <span class="spacer"></span>
      <IconButton icon={powerIcon} label="Quit LocalClip" onclick={() => quiet("quit_app")} />
    </footer>
  {:else if ui && view === "settings"}
    <header class="header settings-header">
      <IconButton icon={backIcon} label="Back" onclick={() => (view = "main")} />
      <p class="t-headline">Settings</p>
    </header>
    <section class="body settings">
      {#if permBlocked}
        <div class="perm">
          <div class="perm-status">
            <img class="icon" src={alert18} alt="" width="18" height="18" />
            <p class="t-body-strong">Clipboard access</p>
            <span class="spacer"></span>
            <p class="t-caption-strong not-allowed">Not allowed</p>
          </div>
          <p class="t-caption sub">
            {ui.clipboard_action === "allow" ? "LocalClip needs access to read what you copy on this Mac." : "LocalClip can't read what you copy on this Mac."}
          </p>
          {#if ui.clipboard_action === "allow"}
            <Button onclick={() => quiet("allow_clipboard_access")}>Allow access</Button>
          {:else}
            <div class="perm-actions">
              <Button onclick={() => quiet("open_clipboard_privacy_settings")}>Open System Settings</Button>
              {#if ui.clipboard_retry}
                <!-- After Allow access stayed blocked: read once more, so a system
                     that never showed a dialog doesn't need a restart (D37). -->
                <Button variant="secondary" onclick={() => quiet("allow_clipboard_access")}>Try again</Button>
              {/if}
            </div>
          {/if}
        </div>
      {/if}

      <div class="group">
        <p class="t-section label">This device</p>
        <div class="rows">
          {#if editingName}
            <form class="name-edit" onsubmit={(e) => (e.preventDefault(), rename())}>
              <!-- svelte-ignore a11y_autofocus -->
              <input class="t-body" bind:value={nameDraft} maxlength="64" autofocus onblur={rename} aria-label="Device name" />
            </form>
          {:else}
            <SettingsRow label="Device name" value={ui.device.name} chevron onclick={() => ((nameDraft = ui?.device.name ?? ""), (editingName = true))} />
          {/if}
        </div>
      </div>

      {#if joined}
        <div class="group">
          <p class="t-section label">Group</p>
          <div class="rows">
            <SettingsRow label="Start a new group" chevron onclick={() => (dialog = { kind: "new-group" })} />
            <div class="row-divider"></div>
            <SettingsRow label="Join another group" chevron onclick={() => ((code = ""), (codeError = ""), (dialog = { kind: "join" }))} />
          </div>
        </div>
      {/if}

      <div class="group">
        <p class="t-section label">General</p>
        <div class="rows">
          <SettingsRow label="Launch at login">
            <Switch checked={ui.autostart} label="Launch at login" onchange={(v) => quiet("set_autostart", { enabled: v })} />
          </SettingsRow>
          {#if joined}
            <div class="row-divider"></div>
            <SettingsRow label="Sync">
              <Switch checked={syncOn} label="Sync" onchange={(v) => quiet("set_sync_enabled", { enabled: v })} />
            </SettingsRow>
          {/if}
        </div>
      </div>

      <div class="group">
        <p class="t-section label">About</p>
        <div class="rows">
          <SettingsRow label="Version" value={ui.app_version} />
          <div class="row-divider"></div>
          <SettingsRow label="Source code on GitHub" chevron onclick={() => quiet("open_source_page")} />
        </div>
      </div>
    </section>
    <footer class="footer settings-footer">
      <p class="t-caption dim-t">LocalClip {ui.app_version}</p>
      <span class="spacer"></span>
      <Button variant="text" onclick={() => quiet("quit_app")}>
        <img class="icon" src={power16} alt="" width="16" height="16" />Quit LocalClip
      </Button>
    </footer>
  {/if}

  {#if ui?.toast}<Toast message={ui.toast.message} kind={ui.toast.kind} />{/if}

  {#if dialog?.kind === "stop"}
    {@const d = dialog.device}
    <Dialog onclose={() => (dialog = null)}>
      <PlatformAvatar platform={d.platform} size={44} />
      <p class="dialog-title">Stop syncing with {d.name}?</p>
      <p class="dialog-body">
        This device will stop syncing with {d.name}. Other devices in the group are not affected. To remove it from everyone, start a new group.
      </p>
      <div class="dialog-actions">
        <Button variant="secondary" full onclick={() => (dialog = null)}>Cancel</Button>
        <Button variant="danger" full disabled={busy} onclick={() => stopSyncing(d)}>Stop syncing</Button>
      </div>
    </Dialog>
  {:else if dialog?.kind === "new-group"}
    <Dialog onclose={() => (dialog = null)}>
      <p class="dialog-title">Start a new group?</p>
      <p class="dialog-body">{machine} leaves the current group and gets a new code. Other devices need the new code to join again.</p>
      <div class="dialog-actions">
        <Button variant="secondary" full onclick={() => (dialog = null)}>Cancel</Button>
        <Button full disabled={busy} onclick={() => createGroup("start_new_group")}>Start new group</Button>
      </div>
    </Dialog>
  {:else if dialog?.kind === "join"}
    <Dialog onclose={() => (dialog = null)}>
      <p class="dialog-title">Join another group</p>
      <p class="dialog-body">{machine} leaves the current group.</p>
      <CodeInput bind:value={code} error={!!codeError} disabled={busy} autofocus oncomplete={join} />
      {#if codeError}<p class="t-caption err">{codeError}</p>{/if}
      <div class="dialog-actions">
        <Button variant="secondary" full onclick={() => (dialog = null)}>Cancel</Button>
      </div>
    </Dialog>
  {/if}
</main>

<style>
  .panel {
    width: 360px;
    display: flex;
    flex-direction: column;
    background: var(--bg-surface);
  }
  .spacer { flex: 1 0 0; }
  .header {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: var(--space-12) var(--space-16);
  }
  .settings-header {
    gap: 4px;
    padding: 10px 16px 10px 8px;
  }
  .pad { padding: 0 var(--space-12) var(--space-12); }
  .body {
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding: 0 var(--space-12) var(--space-12);
  }
  .group-card {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: var(--space-16);
    border-radius: var(--radius-lg);
    background: var(--bg-inverse);
    color: var(--text-on-inverse);
  }
  .code-row {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .code {
    flex: 1 0 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
    white-space: nowrap;
  }
  .dim { opacity: 0.55; }
  .dim80 { opacity: 0.8; white-space: nowrap; }
  .dim60 { opacity: 0.6; }
  .dim-t { color: var(--text-tertiary); white-space: nowrap; }
  .copy-code {
    width: 40px;
    height: 40px;
    border-radius: var(--radius-md);
    display: flex;
    align-items: center;
    justify-content: center;
    background: color-mix(in srgb, var(--text-on-inverse) 12%, transparent);
    flex-shrink: 0;
  }
  .copy-code:hover { background: color-mix(in srgb, var(--text-on-inverse) 20%, transparent); }
  .divider {
    height: 1px;
    background: var(--text-on-inverse);
    opacity: 0.12;
  }
  .sync-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .section {
    display: flex;
    flex-direction: column;
  }
  .section-label {
    display: flex;
    gap: 6px;
    padding: 4px 8px;
    color: var(--text-tertiary);
  }
  .recent {
    max-height: 200px;
    overflow-y: auto;
  }
  .hint { color: var(--text-tertiary); padding: 0 8px; }
  .link {
    color: var(--text-brand);
    font-weight: 600;
    margin-left: 4px;
    text-decoration: underline;
  }
  .footer {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: var(--space-8) var(--space-16);
    border-top: 1px solid var(--border-default);
  }
  .settings-footer { padding: 8px 8px 8px 16px; }

  /* Empty */
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 20px;
    padding: var(--space-16) var(--space-24) var(--space-24);
  }
  .hero {
    position: relative;
    width: 136px;
    height: 136px;
  }
  .ring { position: absolute; left: 0; top: 0; }
  .ring.inner { left: 16px; top: 16px; }
  .hero-logo { position: absolute; left: 36px; top: 36px; }
  .or {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    color: var(--text-tertiary);
    white-space: nowrap;
  }
  .line {
    flex: 1 0 0;
    height: 1px;
    background: var(--border-default);
  }
  .err {
    color: var(--status-offline);
    margin-top: -8px;
  }

  /* Settings */
  .settings { gap: 16px; }
  .perm {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 10px;
    padding: 14px 16px;
    border-radius: 16px;
    background: var(--status-paused-bg);
  }
  .perm-actions {
    display: flex;
    gap: 8px;
  }
  .perm-status {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
  }
  .not-allowed { color: var(--status-paused); }
  .sub { color: var(--text-secondary); }
  .group {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .label {
    padding-left: 16px;
    color: var(--text-tertiary);
  }
  .rows {
    display: flex;
    flex-direction: column;
    border-radius: 16px;
    background: var(--bg-canvas);
    overflow: hidden;
  }
  .row-divider {
    height: 1px;
    margin-left: 16px;
    background: var(--border-default);
  }
  .name-edit { padding: 8px 12px; }
  .name-edit input {
    width: 100%;
    height: 36px;
    padding: 0 10px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    color: var(--text-primary);
    -webkit-user-select: text;
    user-select: text;
  }
</style>
