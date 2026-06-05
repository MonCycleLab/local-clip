<script lang="ts">
  import { onMount, onDestroy } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";

  type Peer = { device_id: string; device_name: string; online: boolean };
  type UiState = {
    device_id: string;
    device_name: string;
    group_code: string;
    peers: Peer[];
    last_received: string | null;
  };

  let state: UiState = $state({
    device_id: "",
    device_name: "",
    group_code: "",
    peers: [],
    last_received: null,
  });

  let editingName = $state(false);
  let nameDraft = $state("");
  let joinOpen = $state(false);
  let joinCode = $state("");
  let inviteOpen = $state(false);
  let kickTarget: Peer | null = $state(null);
  let copied = $state(false);

  let unsub: UnlistenFn | null = null;

  async function refresh() {
    state = await invoke<UiState>("get_state");
  }

  async function copyCode() {
    await navigator.clipboard.writeText(state.group_code);
    copied = true;
    setTimeout(() => (copied = false), 1200);
  }

  async function newGroup() {
    await invoke("new_group");
    await refresh();
  }

  async function submitJoin() {
    const digits = joinCode.replace(/\D/g, "").slice(0, 6);
    if (digits.length !== 6) return;
    try {
      await invoke("join_group", { code: digits });
      joinOpen = false;
      joinCode = "";
      await refresh();
    } catch (e) {
      alert("Could not join: " + e);
    }
  }

  async function commitRename() {
    if (!nameDraft.trim()) return;
    await invoke("rename_device", { name: nameDraft });
    editingName = false;
    await refresh();
  }

  async function confirmKick() {
    if (!kickTarget) return;
    await invoke("kick", { deviceId: kickTarget.device_id });
    kickTarget = null;
    await refresh();
  }

  onMount(async () => {
    unsub = await listen<UiState>("localclip://state", (e) => {
      state = e.payload;
    });
    await refresh();
  });

  onDestroy(() => unsub?.());
</script>

<main class="app">
  <!-- Top pane: this device -->
  <section class="pane">
    <div class="label">This device</div>
    <div class="row">
      {#if editingName}
        <input
          class="name-input"
          bind:value={nameDraft}
          onkeydown={(e) => e.key === "Enter" && commitRename()}
          autofocus
        />
        <button class="text-btn" onclick={commitRename}>Save</button>
        <button class="text-btn" onclick={() => (editingName = false)}>Cancel</button>
      {:else}
        <div class="device-name">{state.device_name || "(loading)"}</div>
        <button
          class="text-btn"
          onclick={() => {
            nameDraft = state.device_name;
            editingName = true;
          }}
        >
          Rename
        </button>
      {/if}
    </div>

    <div class="label" style="margin-top: 14px">Group code</div>
    <div class="code-row">
      <div class="code">{state.group_code || "------"}</div>
      <button class="icon-btn" title="Copy code" onclick={copyCode}>
        {copied ? "✓" : "⧉"}
      </button>
      <button class="text-btn" onclick={newGroup}>New group</button>
    </div>
    <div class="hint">Other devices enter this code to join the group.</div>
  </section>

  <hr />

  <!-- Bottom pane: members -->
  <section class="pane">
    <div class="row">
      <div class="label">Group members</div>
      <div class="spacer"></div>
      <button class="text-btn" onclick={() => (inviteOpen = true)}>+ Add</button>
      <button class="primary-btn" onclick={() => (joinOpen = true)}>Join group</button>
    </div>

    {#if state.peers.length === 0}
      <div class="empty">
        <div class="empty-title">No other devices yet</div>
        <div class="empty-hint">
          Tap "Add" to share this code, or "Join group" to enter another device's code.
        </div>
      </div>
    {:else}
      <ul class="peers">
        {#each state.peers as peer (peer.device_id)}
          <li class="peer">
            <span class="dot online"></span>
            <div class="peer-text">
              <div class="peer-name">{peer.device_name}</div>
              <div class="peer-status">online</div>
            </div>
            <button
              class="icon-btn danger"
              title="Kick this device"
              onclick={() => (kickTarget = peer)}
            >
              ✕
            </button>
          </li>
        {/each}
      </ul>
    {/if}

    {#if state.last_received}
      <hr />
      <div class="label">Last received</div>
      <div class="last">{state.last_received}</div>
    {/if}
  </section>

  <!-- Join dialog -->
  {#if joinOpen}
    <div class="dialog-backdrop" onclick={() => (joinOpen = false)}>
      <div class="dialog" onclick={(e) => e.stopPropagation()}>
        <div class="dialog-title">Join existing group</div>
        <input
          class="code-input"
          maxlength="6"
          placeholder="e.g. 427315"
          bind:value={joinCode}
          oninput={() => (joinCode = joinCode.replace(/\D/g, "").slice(0, 6))}
          onkeydown={(e) => e.key === "Enter" && submitJoin()}
          autofocus
        />
        <div class="dialog-actions">
          <button class="text-btn" onclick={() => (joinOpen = false)}>Cancel</button>
          <button
            class="primary-btn"
            disabled={joinCode.length !== 6}
            onclick={submitJoin}
          >
            Join
          </button>
        </div>
      </div>
    </div>
  {/if}

  <!-- Invite dialog -->
  {#if inviteOpen}
    <div class="dialog-backdrop" onclick={() => (inviteOpen = false)}>
      <div class="dialog" onclick={(e) => e.stopPropagation()}>
        <div class="dialog-title">Add a device</div>
        <div class="hint" style="text-align: center;">
          On the other device, open LocalClip → Join, and enter this code:
        </div>
        <div class="big-code">{state.group_code}</div>
        <div class="dialog-actions">
          <button
            class="primary-btn"
            onclick={async () => {
              await copyCode();
              inviteOpen = false;
            }}
          >
            Copy & close
          </button>
        </div>
      </div>
    </div>
  {/if}

  <!-- Kick confirm -->
  {#if kickTarget}
    <div class="dialog-backdrop" onclick={() => (kickTarget = null)}>
      <div class="dialog" onclick={(e) => e.stopPropagation()}>
        <div class="dialog-title">Kick {kickTarget.device_name}?</div>
        <div class="hint">
          It will stop syncing with this device. You can re-add it later by sharing the code.
        </div>
        <div class="dialog-actions">
          <button class="text-btn" onclick={() => (kickTarget = null)}>Cancel</button>
          <button class="danger-btn" onclick={confirmKick}>Kick</button>
        </div>
      </div>
    </div>
  {/if}
</main>

<style>
  :global(:root) {
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Inter, sans-serif;
    color: #1c1c1e;
    background: #f7f7f8;
    font-size: 14px;
  }
  :global(body) { margin: 0; }

  .app { padding: 18px 20px; max-width: 460px; }

  .pane { display: block; }

  .label { font-size: 11px; text-transform: uppercase; letter-spacing: 0.06em; color: #8a8a8e; margin-bottom: 6px; }

  .row { display: flex; align-items: center; gap: 8px; }
  .spacer { flex: 1; }

  .device-name { font-size: 18px; font-weight: 600; }

  .code-row { display: flex; align-items: center; gap: 10px; margin-top: 2px; }
  .code {
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 28px;
    font-weight: 700;
    letter-spacing: 0.18em;
  }
  .hint { font-size: 12px; color: #8a8a8e; margin-top: 6px; }

  hr { border: none; border-top: 1px solid #e6e6ea; margin: 18px 0; }

  .text-btn {
    background: transparent; border: none; cursor: pointer; padding: 4px 6px;
    color: #007aff; font-weight: 500;
  }
  .text-btn:hover { text-decoration: underline; }

  .icon-btn {
    background: transparent; border: 1px solid transparent; cursor: pointer;
    border-radius: 6px; padding: 4px 8px; font-size: 14px; color: #4d4d52;
  }
  .icon-btn:hover { background: #ececef; }
  .icon-btn.danger { color: #ff3b30; }

  .primary-btn {
    background: #007aff; color: white; border: none; cursor: pointer;
    border-radius: 8px; padding: 6px 12px; font-weight: 500;
  }
  .primary-btn:disabled { opacity: 0.4; cursor: not-allowed; }

  .danger-btn {
    background: #ff3b30; color: white; border: none; cursor: pointer;
    border-radius: 8px; padding: 6px 12px; font-weight: 500;
  }

  .name-input, .code-input {
    border: 1px solid #d0d0d5; border-radius: 6px; padding: 6px 8px; font-size: 14px;
    background: white; color: inherit;
  }
  .code-input {
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 22px; letter-spacing: 0.18em; text-align: center; width: 180px;
  }

  .empty { padding: 28px 0; text-align: center; }
  .empty-title { color: #8a8a8e; font-weight: 500; }
  .empty-hint { font-size: 12px; color: #b0b0b6; margin-top: 4px; }

  .peers { list-style: none; padding: 0; margin: 8px 0 0; }
  .peer {
    display: flex; align-items: center; gap: 10px; padding: 8px 4px;
    border-bottom: 1px solid #f0f0f3;
  }
  .peer:last-child { border-bottom: none; }
  .dot { width: 10px; height: 10px; border-radius: 50%; background: #c0c0c5; flex-shrink: 0; }
  .dot.online { background: #34c759; }
  .peer-text { flex: 1; }
  .peer-name { font-weight: 500; }
  .peer-status { font-size: 11px; color: #8a8a8e; }

  .last {
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 13px; padding: 6px 0; word-break: break-all;
    max-height: 60px; overflow-y: auto;
  }

  .dialog-backdrop {
    position: fixed; inset: 0; background: rgba(0,0,0,0.3);
    display: flex; align-items: center; justify-content: center; z-index: 1000;
  }
  .dialog {
    background: white; border-radius: 12px; padding: 22px; width: 320px;
    box-shadow: 0 20px 60px rgba(0,0,0,0.2);
    display: flex; flex-direction: column; gap: 14px; align-items: center;
  }
  .dialog-title { font-size: 16px; font-weight: 600; }
  .dialog-actions { display: flex; gap: 10px; justify-content: flex-end; width: 100%; }
  .big-code {
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 40px; font-weight: 700; letter-spacing: 0.25em;
  }

  @media (prefers-color-scheme: dark) {
    :global(:root) { color: #f0f0f3; background: #1c1c1e; }
    .hint, .peer-status, .empty-title { color: #8e8e93; }
    .empty-hint { color: #6e6e73; }
    hr { border-top-color: #2c2c2e; }
    .icon-btn:hover { background: #2c2c2e; }
    .dialog { background: #2c2c2e; }
    .name-input, .code-input { background: #1c1c1e; border-color: #3a3a3c; color: #f0f0f3; }
    .peer { border-bottom-color: #2c2c2e; }
  }
</style>
