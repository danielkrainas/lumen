<script lang="ts">
  import { open } from "@tauri-apps/plugin-dialog";
  import { api, nf } from "../api";
  import { app, selection, toast, errorToast, refreshAlbums, refreshOverview } from "../store.svelte";
  import Icon from "./Icon.svelte";

  const ids = () => [...selection];
  const albumId = $derived(app.view.kind === "album" ? app.view.id : null);

  async function favorite(value: boolean) {
    try {
      await api.setFavorite(ids(), value);
      toast(value ? `Added ${selection.size} to favorites` : `Removed ${selection.size} from favorites`);
      selection.clear();
      app.libraryVersion++;
      refreshOverview();
    } catch (e) { errorToast(e); }
  }

  async function removeFromAlbum() {
    if (albumId == null) return;
    try {
      await api.removeFromAlbum(albumId, ids());
      toast(`Removed ${selection.size} from album`);
      selection.clear();
      app.libraryVersion++;
      refreshAlbums();
    } catch (e) { errorToast(e); }
  }

  async function exportSelected() {
    const dest = await open({ directory: true, title: "Export to folder" });
    if (!dest || Array.isArray(dest)) return;
    try {
      toast(`Exporting ${selection.size} items…`);
      const n = await api.exportItems(ids(), dest);
      toast(`Exported ${n} item${n === 1 ? "" : "s"} to ${dest}`);
    } catch (e) { errorToast(e); }
  }
</script>

<div class="bar">
  <button class="icon" onclick={() => selection.clear()} title="Clear selection (Esc)"><Icon name="x" size={20} /></button>
  <span class="count">{nf.format(selection.size)} selected</span>
  <div class="spacer"></div>
  <button class="btn" onclick={() => favorite(true)}><Icon name="heart" size={15} fill /> Favorite</button>
  <button class="btn" onclick={() => favorite(false)}><Icon name="heart" size={15} /> Unfavorite</button>
  <button class="btn" onclick={() => (app.dialog = { kind: "tags", ids: ids() })}><Icon name="tag" size={15} /> Tag</button>
  <button class="btn" onclick={() => (app.dialog = { kind: "album-picker", ids: ids() })}><Icon name="album" size={15} /> Add to album</button>
  {#if albumId != null}
    <button class="btn" onclick={removeFromAlbum}><Icon name="trash" size={15} /> Remove from album</button>
  {/if}
  <button class="btn" onclick={exportSelected}><Icon name="export" size={15} /> Export</button>
</div>

<style>
  .bar {
    display: flex; align-items: center; gap: 8px;
    padding: 10px 20px;
    background: var(--accent-soft);
    border-bottom: 1px solid var(--border);
    min-height: 59px;
  }
  .count { font-weight: 600; font-size: 15px; }
  .spacer { flex: 1; }
  .icon { background: none; border: 0; color: var(--text); padding: 6px; border-radius: 50%; display: flex; }
  .icon:hover { background: var(--hover); }
</style>
