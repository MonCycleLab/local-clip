<script lang="ts">
  // IconButton: 32 px ghost button, 18 px icon.
  let { icon, label, size = 18, disabled = false, active = false, onclick }: {
    icon: string;
    label: string;
    size?: number;
    disabled?: boolean;
    active?: boolean;
    onclick?: (e: MouseEvent) => void;
  } = $props();
</script>

<button type="button" class="ib" class:active aria-label={label} title={label} {disabled} {onclick}>
  <img class="icon" src={icon} alt="" width={size} height={size} />
</button>

<style>
  .ib {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 32px;
    height: 32px;
    border-radius: var(--radius-sm);
    flex-shrink: 0;
  }
  .ib:hover:not(:disabled),
  .ib.active { background: var(--bg-subtle); }
  .ib:disabled { opacity: 0.35; }
</style>
