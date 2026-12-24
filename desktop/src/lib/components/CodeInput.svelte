<script lang="ts">
  // CodeInput: six cells, auto-submits on the 6th digit, takes
  // a pasted "427 315". One real <input> under the cells does the typing.
  import { codeDigits } from "$lib/ui";
  let {
    value = $bindable(""),
    error = false,
    disabled = false,
    autofocus = false,
    oncomplete,
  }: {
    value?: string;
    error?: boolean;
    disabled?: boolean;
    autofocus?: boolean;
    oncomplete: (code: string) => void;
  } = $props();
  let input: HTMLInputElement | undefined = $state();
  let focused = $state(false);

  $effect(() => {
    if (autofocus) input?.focus();
  });

  function oninput() {
    if (!input) return;
    value = codeDigits(input.value);
    input.value = value;
    error = false;
    if (value.length === 6) oncomplete(value);
  }
</script>

<label class="code" class:error>
  <input
    bind:this={input}
    class="hidden-input"
    inputmode="numeric"
    autocomplete="one-time-code"
    aria-label="6-digit group code"
    {disabled}
    {oninput}
    onfocus={() => (focused = true)}
    onblur={() => (focused = false)}
  />
  {#each Array(6) as _, i}
    {@const isCaret = focused && i === Math.min(value.length, 5) && value.length < 6}
    <span class="cell" class:focused={isCaret}>
      <span class="t-code-m">{value[i] ?? ""}</span>
      {#if isCaret && !value[i]}<span class="caret"></span>{/if}
    </span>
  {/each}
</label>

<style>
  .code {
    position: relative;
    display: flex;
    gap: var(--space-8);
    cursor: text;
  }
  .hidden-input {
    position: absolute;
    inset: 0;
    opacity: 0;
    width: 100%;
    height: 100%;
    border: 0;
    padding: 0;
    font-size: 16px;
    caret-color: transparent;
    cursor: text;
  }
  .cell {
    width: 44px;
    height: 52px;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: var(--radius-sm);
    background: var(--bg-subtle);
    border: 1px solid var(--border-default);
    color: var(--text-primary);
    pointer-events: none;
  }
  .cell.focused { border: 2px solid var(--brand-primary); }
  .error .cell { border: 1px solid var(--status-offline); }
  .error .cell.focused { border: 2px solid var(--status-offline); }
  .caret {
    width: 2px;
    height: 22px;
    background: var(--brand-primary);
  }
</style>
