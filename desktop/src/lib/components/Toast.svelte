<script lang="ts">
  // Toast.
  import alertInverse from "$lib/icons/alert-inverse.svg";
  let { message, kind }: { message: string; kind: "warning" | "error" } = $props();
</script>

<div class="toast" role="status">
  <span class="badge {kind}"><img class="icon" src={alertInverse} alt="" width="16" height="16" /></span>
  <p class="t-body-strong msg">{message}</p>
</div>

<style>
  .toast {
    position: fixed;
    left: 50%;
    bottom: 56px;
    transform: translateX(-50%);
    z-index: 30;
    display: flex;
    align-items: center;
    gap: 10px;
    max-width: calc(100% - 24px);
    padding: 10px 16px 10px 12px;
    border-radius: var(--radius-full);
    background: var(--bg-inverse);
    filter: drop-shadow(0 18px 24px #08121a2e) drop-shadow(0 2px 3px #08121a1f);
  }
  .badge {
    width: 28px;
    height: 28px;
    border-radius: 14px;
    display: flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }
  .warning { background: var(--status-paused); }
  .error { background: var(--status-offline); }
  .msg {
    color: var(--text-on-inverse);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
