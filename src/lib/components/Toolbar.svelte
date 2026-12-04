<script lang="ts">
  import { app } from "../store.svelte";
  import type { GroupBy } from "../api";
  import Icon from "./Icon.svelte";
  import type { Snippet } from "svelte";

  let { title, actions, grouping = true }: { title: string; actions?: Snippet; grouping?: boolean } = $props();

  let query = $state(app.search.query);
  let timer: ReturnType<typeof setTimeout> | undefined;
  function onQuery() {
    clearTimeout(timer);
    timer = setTimeout(() => (app.search.query = query), 220);
  }

  let showFilters = $state(false);
  const activeFilters = $derived(
    (app.search.from ? 1 : 0) + (app.search.to ? 1 : 0) + app.search.tags.length + (app.search.kind !== "all" ? 1 : 0),
  );

  function toggleTag(id: number) {
    const t = app.search.tags;
    app.search.tags = t.includes(id) ? t.filter((x) => x !== id) : [...t, id];
  }

  function clearFilters() {
    app.search.from = "";
    app.search.to = "";
    app.search.tags = [];
    app.search.kind = "all";
    query = "";
    app.search.query = "";
  }

  const groupOptions: { v: GroupBy; label: string }[] = [
    { v: "day", label: "Day" },
    { v: "month", label: "Month" },
    { v: "year", label: "Year" },
  ];
</script>

<div class="toolbar">
  <h1>{title}</h1>
  {@render actions?.()}
  <div class="spacer"></div>

  <label class="search">
    <Icon name="search" size={16} />
    <input
      type="search"
      placeholder="Search filenames and tags"
      bind:value={query}
      oninput={onQuery}
      onkeydown={(e) => { if (e.key === "Escape") { query = ""; app.search.query = ""; (e.target as HTMLElement).blur(); } }}
    />
  </label>

  <div class="seg">
    {#each [["all", "All"], ["photo", "Photos"], ["video", "Videos"]] as [v, label] (v)}
      <button class:on={app.search.kind === v} onclick={() => (app.search.kind = v as "all" | "photo" | "video")}>{label}</button>
    {/each}
  </div>

  <div class="pop-wrap">
    <button class="btn" class:on={activeFilters > 0} onclick={() => (showFilters = !showFilters)}>
      <Icon name="calendar" size={15} /> Filters{activeFilters ? ` (${activeFilters})` : ""} <Icon name="down" size={14} />
    </button>
    {#if showFilters}
      <div class="backdrop" role="presentation" onclick={() => (showFilters = false)}></div>
      <div class="pop">
        <div class="row">
          <label>From <input type="date" bind:value={app.search.from} /></label>
          <label>To <input type="date" bind:value={app.search.to} /></label>
        </div>
        <div class="tags-title">Tags {#if app.search.tags.length > 1}<span class="muted">(items with all selected)</span>{/if}</div>
        <div class="tags">
          {#each app.tags as t (t.id)}
            <button class="tag" class:on={app.search.tags.includes(t.id)} onclick={() => toggleTag(t.id)}>
              {t.name} <span class="muted">{t.count}</span>
            </button>
          {:else}
            <span class="muted">No tags yet. Select photos and choose “Tag”.</span>
          {/each}
        </div>
        <div class="row end">
          <button class="btn" onclick={clearFilters}>Clear all</button>
          <button class="btn primary" onclick={() => (showFilters = false)}>Done</button>
        </div>
      </div>
    {/if}
  </div>

  {#if grouping}
    <div class="seg">
      {#each groupOptions as g (g.v)}
        <button class:on={app.groupBy === g.v} onclick={() => (app.groupBy = g.v)}>{g.label}</button>
      {/each}
    </div>
  {/if}
  <input class="size" type="range" min="90" max="360" step="10" bind:value={app.tileSize} title="Thumbnail size" />
</div>

<style>
  .toolbar {
    display: flex; align-items: center; gap: 10px;
    padding: 12px 20px;
    border-bottom: 1px solid var(--border);
    flex-wrap: wrap;
  }
  h1 { margin: 0; font-size: 20px; font-weight: 600; white-space: nowrap; max-width: 380px; overflow: hidden; text-overflow: ellipsis; }
  .spacer { flex: 1; }
  .search {
    display: flex; align-items: center; gap: 8px;
    background: var(--panel-2); border: 1px solid var(--border);
    border-radius: 18px; padding: 0 12px; color: var(--muted);
    width: 260px;
  }
  .search:focus-within { border-color: var(--accent); }
  .search input { border: 0; background: none; padding: 7px 0; width: 100%; outline: none; }
  .seg { display: flex; background: var(--panel-2); border: 1px solid var(--border); border-radius: 16px; padding: 2px; }
  .seg button { background: none; border: 0; color: var(--muted); padding: 4px 11px; border-radius: 14px; font-size: 13px; }
  .seg button.on { background: var(--accent-soft); color: var(--accent); font-weight: 600; }
  .btn.on { border-color: var(--accent); color: var(--accent); }
  .size { width: 100px; }
  .pop-wrap { position: relative; }
  .backdrop { position: fixed; inset: 0; z-index: 19; }
  .pop {
    position: absolute; right: 0; top: calc(100% + 6px); z-index: 20;
    width: 360px;
    background: var(--panel); border: 1px solid var(--border); border-radius: 10px;
    box-shadow: 0 10px 40px rgba(0,0,0,0.5);
    padding: 14px;
    display: flex; flex-direction: column; gap: 12px;
  }
  .row { display: flex; gap: 10px; }
  .row label { display: flex; flex-direction: column; gap: 4px; font-size: 12px; color: var(--muted); flex: 1; }
  .row.end { justify-content: flex-end; }
  .tags-title { font-size: 12px; color: var(--muted); }
  .tags { display: flex; flex-wrap: wrap; gap: 6px; max-height: 180px; overflow-y: auto; }
  .tag { background: var(--panel-2); border: 1px solid var(--border); border-radius: 14px; padding: 3px 10px; font-size: 12px; color: var(--text); }
  .tag.on { background: var(--accent); border-color: var(--accent); color: white; }
  .tag.on .muted { color: rgba(255,255,255,0.75); }
  .muted { color: var(--muted); font-size: 11px; }
</style>
