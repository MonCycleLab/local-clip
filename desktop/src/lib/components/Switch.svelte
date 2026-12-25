<script lang="ts">
  // Switch: 36 x 20 track, 16 px knob. Drawn in CSS so the off
  // state and the transition exist (the design only exports "on").
  let { checked, label, disabled = false, onchange }: {
    checked: boolean;
    label: string;
    disabled?: boolean;
    onchange: (v: boolean) => void;
  } = $props();
</script>

<button
  type="button"
  role="switch"
  aria-checked={checked}
  aria-label={label}
  class="switch"
  class:on={checked}
  {disabled}
  onclick={() => onchange(!checked)}
><span class="knob"></span></button>

<style>
  .switch {
    position: relative;
    width: 36px;
    height: 20px;
    border-radius: var(--radius-full);
    background: var(--border-strong);
    flex-shrink: 0;
    transition: background 0.15s;
  }
  .switch.on { background: var(--brand-primary); }
  .switch:disabled { opacity: 0.5; }
  .knob {
    position: absolute;
    top: 2px;
    left: 2px;
    width: 16px;
    height: 16px;
    border-radius: 50%;
    background: var(--bg-surface); /* design: Switch knob is bg/surface */
    box-shadow: 0 1px 2px #08121a33;
    transition: transform 0.15s;
  }
  .on .knob { transform: translateX(16px); }
</style>
