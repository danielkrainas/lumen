<script lang="ts">
  import { api, nf, thumbUrl } from "../api";
  import { app, setView, toast, errorToast, refreshAlbums, prompt, selection, DRAG_MIME, type View } from "../store.svelte";
  import Icon from "./Icon.svelte";

  const o = $derived(app.overview);

  const nav: { label: string; icon: string; view: View; count?: () => number | undefined }[] = [
    { label: "Photos", icon: "image", view: { kind: "photos" }, count: () => o?.total },
    { label: "Favorites", icon: "heart", view: { kind: "favorites" }, count: () => o?.favorites },
    { label: "Videos", icon: "film", view: { kind: "videos" }, count: () => o?.videos },
    { label: "Albums", icon: "album", view: { kind: "albums" } },
    { label: "Folders", icon: "folder", view: { kind: "folders", dir: null, recursive: true } },
    { label: "Places", icon: "pin", view: { kind: "places" }, count: () => o?.with_location },
    { label: "Duplicates", icon: "copy", view: { kind: "duplicates" } },
  ];

  function isActive(v: View): boolean {
    const cur = app.view.kind;
    if (v.kind === "albums") return cur === "albums";
    if (v.kind === "places") return cur === "places" || cur === "place";
    return cur === v.kind;
  }

  let dropTarget = $state<number | null>(null);

  async function dropOnAlbum(e: DragEvent, albumId: number) {
    e.preventDefault();
    dropTarget = null;
    const raw = e.dataTransfer?.getData(DRAG_MIME);
    if (!raw) return;
    try {
      const ids = JSON.parse(raw) as number[];
      const added = await api.addToAlbum(albumId, ids);
      const name = app.albums.find((a) => a.id === albumId)?.name ?? "album";
      toast(`Added ${added} item${added === 1 ? "" : "s"} to “${name}”`);
      selection.clear();
      refreshAlbums();
    } catch (err) { errorToast(err); }
  }

  async function newAlbum() {
    const name = await prompt("New album", "Album name", "", "Create");
    if (!name) return;
    try {
      const ids = [...selection];
      const id = await api.createAlbum(name, ids);
      await refreshAlbums();
      if (ids.length) toast(`Created “${name}” with ${ids.length} item${ids.length === 1 ? "" : "s"}`);
      selection.clear();
      setView({ kind: "album", id });
    } catch (e) { errorToast(e); }
  }
</script>

<nav class="sidebar">
  <div class="brand">
    <svg viewBox="0 0 1024 1024" width="26" height="26" aria-hidden="true">
      <rect x="64" y="64" width="896" height="896" rx="200" fill="#1f2937" />
      <circle cx="620" cy="390" r="130" fill="#fbbf24" />
      <path d="M150 790 L400 470 L560 660 L660 560 L874 790 Z" fill="#60a5fa" />
    </svg>
    <span>Lumen</span>
  </div>

  <button class="import-btn" onclick={() => (app.dialog = { kind: "import" })}>
    <Icon name="import" size={16} /> Import
  </button>

  <ul>
    {#each nav as n (n.label)}
      <li>
        <button class="item" class:active={isActive(n.view)} onclick={() => setView(n.view)}>
          <Icon name={n.icon} size={18} />
          <span class="label">{n.label}</span>
          {#if n.count && n.count()}<span class="count">{nf.format(n.count() ?? 0)}</span>{/if}
        </button>
      </li>
    {/each}
  </ul>

  <div class="section-title">
    <span>Albums</span>
    <button class="mini" onclick={newAlbum} title="New album"><Icon name="plus" size={14} /></button>
  </div>
  <ul class="albums">
    {#each app.albums as a (a.id)}
      <li>
        <button
          class="item album"
          class:active={app.view.kind === "album" && app.view.id === a.id}
          class:drop={dropTarget === a.id}
          onclick={() => setView({ kind: "album", id: a.id })}
          ondragover={(e) => { if (e.dataTransfer?.types.includes(DRAG_MIME)) { e.preventDefault(); dropTarget = a.id; } }}
          ondragleave={() => (dropTarget = null)}
          ondrop={(e) => dropOnAlbum(e, a.id)}
        >
          {#if a.cover_id}
            <img src={thumbUrl(a.cover_id, "s", a.cover_mtime ?? 0)} alt="" />
          {:else}
            <span class="cover-empty"><Icon name="album" size={12} /></span>
          {/if}
          <span class="label">{a.name}</span>
          <span class="count">{a.count}</span>
        </button>
      </li>
    {:else}
      <li class="hint">Create an album, then drag photos onto it.</li>
    {/each}
  </ul>

  <div class="grow"></div>
  <button class="item" class:active={app.view.kind === "settings"} onclick={() => setView({ kind: "settings" })}>
    <Icon name="settings" size={18} />
    <span class="label">Settings</span>
  </button>
</nav>

<style>
  .sidebar {
    width: 232px; flex-shrink: 0;
    background: var(--panel);
    border-right: 1px solid var(--border);
    display: flex; flex-direction: column;
    padding: 14px 10px;
    overflow-y: auto;
  }
  .brand { display: flex; align-items: center; gap: 10px; padding: 4px 10px 16px; font-size: 19px; font-weight: 650; letter-spacing: 0.01em; }
  .import-btn {
    display: flex; align-items: center; justify-content: center; gap: 8px;
    margin: 0 6px 14px; padding: 9px;
    background: var(--accent); color: white; border: 0; border-radius: 20px; font-weight: 600;
  }
  .import-btn:hover { filter: brightness(1.1); }
  ul { list-style: none; margin: 0; padding: 0; }
  .item {
    width: 100%;
    display: flex; align-items: center; gap: 12px;
    padding: 8px 12px;
    background: none; border: 0; border-radius: 20px;
    color: var(--text); text-align: left; font-size: 14px;
  }
  .item:hover { background: var(--hover); }
  .item.active { background: var(--accent-soft); color: var(--accent); font-weight: 600; }
  .item.drop { background: var(--accent); color: white; }
  .label { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .count { font-size: 11px; color: var(--muted); }
  .section-title {
    display: flex; align-items: center; justify-content: space-between;
    margin: 18px 12px 6px;
    font-size: 11px; font-weight: 600; text-transform: uppercase; letter-spacing: 0.08em; color: var(--muted);
  }
  .mini { background: none; border: 0; color: var(--muted); padding: 3px; border-radius: 50%; display: flex; }
  .mini:hover { background: var(--hover); color: var(--text); }
  .album { padding: 5px 12px; font-size: 13px; }
  .album img, .cover-empty { width: 24px; height: 24px; border-radius: 4px; object-fit: cover; flex-shrink: 0; }
  .cover-empty { background: var(--panel-2); display: flex; align-items: center; justify-content: center; color: var(--muted); }
  .hint { font-size: 12px; color: var(--muted); padding: 4px 12px; line-height: 1.4; }
  .grow { flex: 1; min-height: 12px; }
</style>
