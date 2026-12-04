<script lang="ts">
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { api, type ImportStatus, type ScanStatus } from "./lib/api";
  import {
    app, selection, currentFilter, setView, toast, errorToast, prompt, confirmDialog,
    refreshOverview, refreshAlbums, refreshTags,
  } from "./lib/store.svelte";
  import Sidebar from "./lib/components/Sidebar.svelte";
  import Toolbar from "./lib/components/Toolbar.svelte";
  import SelectionBar from "./lib/components/SelectionBar.svelte";
  import StatusBar from "./lib/components/StatusBar.svelte";
  import MediaGrid from "./lib/components/MediaGrid.svelte";
  import Viewer from "./lib/components/Viewer.svelte";
  import Dialogs from "./lib/components/Dialogs.svelte";
  import Icon from "./lib/components/Icon.svelte";
  import AlbumsView from "./lib/views/AlbumsView.svelte";
  import FoldersView from "./lib/views/FoldersView.svelte";
  import PlacesView from "./lib/views/PlacesView.svelte";
  import DuplicatesView from "./lib/views/DuplicatesView.svelte";
  import SettingsView from "./lib/views/SettingsView.svelte";
  import Welcome from "./lib/views/Welcome.svelte";

  let ready = $state(false);
  let dropping = $state(false);

  onMount(() => {
    const unlisten: Promise<() => void>[] = [];
    let changeTimer: ReturnType<typeof setTimeout> | undefined;

    unlisten.push(listen("library-changed", () => {
      clearTimeout(changeTimer);
      changeTimer = setTimeout(() => {
        app.libraryVersion++;
        refreshOverview();
        refreshAlbums();
      }, 600);
    }));
    unlisten.push(listen<ScanStatus>("scan-progress", (e) => {
      const wasRunning = app.scan?.running;
      app.scan = e.payload;
      if (wasRunning && !e.payload.running) refreshOverview();
    }));
    unlisten.push(listen<{ pending: number }>("thumbs-progress", (e) => {
      app.thumbsPending = e.payload.pending;
      app.thumbEpoch++;
    }));
    unlisten.push(listen<ImportStatus>("import-progress", (e) => { app.import = e.payload; }));
    unlisten.push(listen("import-finished", () => {
      const s = app.import;
      if (!s) return;
      const parts = [`${s.copied} copied`];
      if (s.duplicates) parts.push(`${s.duplicates} already in library`);
      if (s.failed) parts.push(`${s.failed} failed`);
      toast(`Import ${s.cancelled ? "cancelled" : "finished"}: ${parts.join(", ")}`, s.failed ? "error" : "info");
      if (s.failed && s.errors.length) console.warn("import errors", s.errors);
    }));

    // Files/folders dropped from the desktop open the import dialog.
    unlisten.push(getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload;
      if (p.type === "enter") dropping = p.paths.length > 0;
      else if (p.type === "leave") dropping = false;
      else if (p.type === "drop") {
        dropping = false;
        if (p.paths.length) app.dialog = { kind: "import", sources: p.paths };
      }
    }));

    Promise.all([refreshOverview(), refreshAlbums(), refreshTags()]).finally(() => (ready = true));
    // Keep counts fresh while background work runs.
    const poll = setInterval(() => {
      if (app.scan?.running || app.import?.running || app.thumbsPending > 0) refreshOverview();
    }, 4000);

    return () => {
      clearInterval(poll);
      unlisten.forEach((u) => u.then((f) => f()).catch(() => {}));
    };
  });

  const hasRoots = $derived((app.overview?.roots.length ?? 0) > 0);
  const filter = $derived(currentFilter());
  const album = $derived(app.view.kind === "album" ? app.albums.find((a) => a.id === (app.view as { id: number }).id) : undefined);

  const gridViews = ["photos", "favorites", "videos", "album", "place"];
  const isGrid = $derived(gridViews.includes(app.view.kind));
  const title = $derived.by(() => {
    const v = app.view;
    switch (v.kind) {
      case "photos": return "Photos";
      case "favorites": return "Favorites";
      case "videos": return "Videos";
      case "album": return album?.name ?? "Album";
      case "place": return `Near ${v.lat.toFixed(1)}°, ${v.lon.toFixed(1)}°`;
      default: return "";
    }
  });
  const empty = $derived.by((): [string, string] => {
    const s = app.search;
    if (s.query || s.from || s.to || s.tags.length || s.kind !== "all") return ["No matches", "Try a different search or clear the filters."];
    switch (app.view.kind) {
      case "favorites": return ["No favorites yet", "Press F in the viewer, or select photos and choose Favorite."];
      case "videos": return ["No videos yet", ""];
      case "album": return ["This album is empty", "Select photos in the timeline and choose “Add to album”, or drag them onto the album in the sidebar."];
      default:
        return app.scan?.running
          ? ["Scanning your library…", "Photos will appear here as they're found."]
          : ["No photos yet", "Add a library folder in Settings or import from a card."];
    }
  });

  async function renameAlbum() {
    if (!album) return;
    const name = await prompt("Rename album", "Album name", album.name, "Rename");
    if (!name) return;
    try { await api.renameAlbum(album.id, name); refreshAlbums(); } catch (e) { errorToast(e); }
  }
  async function deleteAlbum() {
    if (!album) return;
    const ok = await confirmDialog("Delete album?", `“${album.name}” will be deleted. The photos stay in your library.`, "Delete", true);
    if (!ok) return;
    try { await api.deleteAlbum(album.id); await refreshAlbums(); setView({ kind: "albums" }); } catch (e) { errorToast(e); }
  }
</script>

<div class="app">
  <Sidebar />
  <main>
    {#if !ready}
      <div class="loading"><span class="spinner"></span></div>
    {:else if !hasRoots && app.view.kind !== "settings"}
      <Welcome />
    {:else if isGrid}
      {#if selection.size > 0}
        <SelectionBar />
      {:else}
        <Toolbar {title} grouping={true}>
          {#snippet actions()}
            {#if app.view.kind === "album" && album}
              <button class="icon-btn" onclick={renameAlbum} title="Rename album"><Icon name="edit" size={16} /></button>
              <button class="icon-btn" onclick={deleteAlbum} title="Delete album"><Icon name="trash" size={16} /></button>
            {:else if app.view.kind === "place"}
              <button class="btn" onclick={() => setView({ kind: "places" })}><Icon name="left" size={14} /> All places</button>
            {/if}
          {/snippet}
        </Toolbar>
      {/if}
      <MediaGrid {filter} groupBy={app.groupBy} emptyTitle={empty[0]} emptyText={empty[1]} />
    {:else if app.view.kind === "albums"}
      <AlbumsView />
    {:else if app.view.kind === "folders"}
      {#if selection.size > 0}<SelectionBar />{/if}
      <FoldersView />
    {:else if app.view.kind === "places"}
      <PlacesView />
    {:else if app.view.kind === "duplicates"}
      <DuplicatesView />
    {:else if app.view.kind === "settings"}
      <SettingsView />
    {/if}
    <StatusBar />
  </main>
</div>

{#if app.viewer}<Viewer />{/if}
<Dialogs />

{#if dropping}
  <div class="drop-overlay"><Icon name="import" size={48} /><div>Drop to import</div></div>
{/if}

<div class="toasts">
  {#each app.toasts as t (t.id)}
    <div class="toast" class:error={t.kind === "error"}>{t.text}</div>
  {/each}
</div>

<style>
  .app { display: flex; height: 100vh; }
  main { flex: 1; display: flex; flex-direction: column; min-width: 0; }
  .loading { flex: 1; display: flex; align-items: center; justify-content: center; }
  .icon-btn { background: none; border: 0; color: var(--muted); padding: 6px; border-radius: 50%; display: flex; }
  .icon-btn:hover { background: var(--hover); color: var(--text); }
  .drop-overlay {
    position: fixed; inset: 12px; z-index: 200;
    border: 3px dashed var(--accent); border-radius: 16px;
    background: rgba(20, 30, 50, 0.75);
    display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 12px;
    color: var(--accent); font-size: 20px; font-weight: 600;
    pointer-events: none;
  }
  .toasts { position: fixed; bottom: 40px; left: 50%; transform: translateX(-50%); z-index: 300; display: flex; flex-direction: column; gap: 8px; align-items: center; }
  .toast {
    background: var(--panel-2); color: var(--text);
    border: 1px solid var(--border);
    padding: 10px 18px; border-radius: 8px; font-size: 13px;
    box-shadow: 0 6px 24px rgba(0,0,0,0.5);
    animation: up 0.18s ease;
    max-width: 640px;
  }
  .toast.error { border-color: var(--danger); }
  .spinner {
    width: 24px; height: 24px; border-radius: 50%;
    border: 3px solid var(--accent); border-right-color: transparent;
    animation: spin 0.8s linear infinite;
  }
  @keyframes spin { to { transform: rotate(360deg); } }
  @keyframes up { from { transform: translateY(8px); opacity: 0; } }
</style>
