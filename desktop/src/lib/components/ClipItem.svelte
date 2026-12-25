<script lang="ts">
  // ClipItem. Whole row or the button copies it again; items
  // over the 16 MB budget say so and the button is greyed.
  import IconButton from "./IconButton.svelte";
  import copy from "$lib/icons/copy.svg";
  import textIcon from "$lib/icons/clip-text.svg";
  import { recentMeta, type RecentItem } from "$lib/ui";
  let { item, now, oncopy }: { item: RecentItem; now: number; oncopy: (i: RecentItem) => void } = $props();
  const title = $derived(
    item.kind === "text" ? (item.text_preview ?? "").replace(/\s+/g, " ").trim() : `Image ${item.width} × ${item.height}`,
  );
</script>

<div
  class="row"
  class:disabled={!item.recopy_available}
  role="button"
  tabindex="-1"
  onclick={() => item.recopy_available && oncopy(item)}
  onkeydown={(e) => e.key === "Enter" && item.recopy_available && oncopy(item)}
>
  {#if item.kind === "image" && item.thumb_data_url}
    <div class="lead img" style:background-image="url({item.thumb_data_url})"></div>
  {:else if item.kind === "image"}
    <div class="lead img gradient"></div>
  {:else}
    <div class="lead text-bg"><img class="icon" src={textIcon} alt="" width="20" height="20" /></div>
  {/if}
  <div class="text">
    <p class="t-body content">{title}</p>
    <p class="t-caption meta" class:too-large={!item.recopy_available}>{recentMeta(item, now)}</p>
  </div>
  <IconButton
    icon={copy}
    label="Copy again"
    disabled={!item.recopy_available}
    onclick={(e) => {
      e.stopPropagation();
      oncopy(item);
    }}
  />
</div>

<style>
  .row {
    display: flex;
    align-items: center;
    gap: var(--space-12);
    padding: var(--space-8);
    border-radius: var(--radius-md);
    cursor: pointer;
  }
  .row:hover:not(.disabled) { background: var(--bg-canvas); }
  .row.disabled { cursor: default; }
  .lead {
    width: 40px;
    height: 40px;
    border-radius: var(--radius-sm);
    flex-shrink: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
  }
  .text-bg { background: var(--content-text-bg); }
  .img {
    background-size: cover;
    background-position: center;
    background-color: var(--bg-subtle);
  }
  .gradient {
    background-image: linear-gradient(126.87deg, rgb(252, 209, 224) 0%, rgb(199, 184, 250) 39.286%, rgb(140, 204, 250) 71.429%);
  }
  .text {
    flex: 1 0 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
    overflow: hidden;
  }
  .content,
  .meta {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .meta { color: var(--text-tertiary); }
  .meta.too-large { color: var(--status-paused); }
</style>
