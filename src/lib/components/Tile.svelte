<script lang="ts">
  import { thumbUrl, formatDuration, type Item } from "../api";
  import { app } from "../store.svelte";
  import Icon from "./Icon.svelte";

  let {
    item, size, selected, selecting, onclick, ontoggle, ondragstart,
  }: {
    item: Item | undefined;
    size: number;
    selected: boolean;
    selecting: boolean;
    onclick: (e: MouseEvent) => void;
    ontoggle: (e: MouseEvent) => void;
    ondragstart: (e: DragEvent) => void;
  } = $props();

  let failed = $state(false);
  let loaded = $state(false);
  let retry = $state(0);

  // Thumbnails that weren't ready yet get retried as the background worker progresses.
  $effect(() => {
    const epoch = app.thumbEpoch;
    if (failed && item && item.thumb_state !== 2) {
      failed = false;
      retry = epoch;
    }
  });

  // Reset when the tile is reused for a different item.
  let lastId = -1;
  $effect.pre(() => {
    const id = item?.id ?? -1;
    if (id !== lastId) {
      lastId = id;
      failed = false;
      loaded = false;
    }
  });
</script>

<div
  class="tile"
  class:selected
  class:selecting
  style:width="{size}px"
  style:height="{size}px"
  role="button"
  tabindex="-1"
  draggable={item ? "true" : "false"}
  onclick={onclick}
  onkeydown={() => {}}
  ondragstart={ondragstart}
>
  {#if item}
    {#if !failed && item.thumb_state !== 2}
      <img
        src={thumbUrl(item.id, "s", item.mtime, retry)}
        alt={item.filename}
        decoding="async"
        draggable="false"
        class:loaded
        onload={() => (loaded = true)}
        onerror={() => (failed = true)}
      />
    {:else}
      <div class="placeholder" title={item.filename}>
        <Icon name={item.media_type === 1 ? "film" : "image"} size={28} />
        <span>{item.thumb_state === 2 ? item.filename : ""}</span>
      </div>
    {/if}
    {#if item.media_type === 1}
      <div class="badge video"><Icon name="play" size={11} fill />{formatDuration(item.duration)}</div>
    {/if}
    {#if item.favorite}
      <div class="badge fav"><Icon name="heart" size={14} fill /></div>
    {/if}
    <button class="check" class:on={selected} aria-label="Select" onclick={(e) => { e.stopPropagation(); ontoggle(e); }}>
      <Icon name="check" size={14} />
    </button>
  {/if}
</div>

<style>
  .tile {
    position: relative;
    overflow: hidden;
    background: var(--tile-bg);
    border-radius: 3px;
    cursor: pointer;
    transition: transform 0.12s ease;
  }
  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
    opacity: 0;
    transition: opacity 0.18s ease;
  }
  img.loaded { opacity: 1; }
  .placeholder {
    width: 100%; height: 100%;
    display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 6px;
    color: var(--muted);
    font-size: 11px;
    padding: 8px;
    text-align: center;
    word-break: break-all;
  }
  .selected { transform: scale(0.88); border-radius: 6px; }
  .selected::after {
    content: ""; position: absolute; inset: 0;
    box-shadow: inset 0 0 0 3px var(--accent);
    border-radius: 6px;
    pointer-events: none;
  }
  .badge {
    position: absolute;
    display: flex; align-items: center; gap: 3px;
    font-size: 11px; font-weight: 600;
    color: white;
    text-shadow: 0 1px 2px rgba(0,0,0,0.7);
    filter: drop-shadow(0 1px 2px rgba(0,0,0,0.6));
  }
  .badge.video { right: 6px; bottom: 5px; }
  .badge.fav { left: 6px; bottom: 5px; color: var(--fav); }
  .check {
    position: absolute; top: 6px; left: 6px;
    width: 22px; height: 22px;
    border-radius: 50%;
    border: 2px solid rgba(255,255,255,0.85);
    background: rgba(0,0,0,0.25);
    color: transparent;
    display: flex; align-items: center; justify-content: center;
    padding: 0;
    opacity: 0;
    transition: opacity 0.1s;
  }
  .tile:hover .check, .selecting .check { opacity: 1; }
  .tile:hover::before {
    content: ""; position: absolute; inset: 0 0 auto 0; height: 50px;
    background: linear-gradient(rgba(0,0,0,0.35), transparent);
    pointer-events: none;
  }
  .check.on { background: var(--accent); border-color: var(--accent); color: white; opacity: 1; }
</style>
