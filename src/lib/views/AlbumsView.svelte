<script lang="ts">
  import { api, nf, thumbUrl } from "../api";
  import { app, setView, prompt, errorToast, refreshAlbums } from "../store.svelte";
  import Icon from "../components/Icon.svelte";

  async function create() {
    const name = await prompt("New album", "Album name", "", "Create");
    if (!name) return;
    try {
      const id = await api.createAlbum(name);
      await refreshAlbums();
      setView({ kind: "album", id });
    } catch (e) { errorToast(e); }
  }
</script>

<div class="toolbar">
  <h1>Albums</h1>
  <div class="spacer"></div>
  <button class="btn primary" onclick={create}><Icon name="plus" size={15} /> New album</button>
</div>

<div class="scroll">
  {#if app.albums.length === 0}
    <div class="empty">
      <Icon name="album" size={48} />
      <h2>No albums yet</h2>
      <p>Create an album, then select photos and choose “Add to album” — or drag them onto the album in the sidebar.</p>
    </div>
  {:else}
    <div class="cards">
      {#each app.albums as a (a.id)}
        <button class="card" onclick={() => setView({ kind: "album", id: a.id })}>
          <div class="cover">
            {#if a.cover_id}
              <img src={thumbUrl(a.cover_id, "s", a.cover_mtime ?? 0)} alt="" />
            {:else}
              <Icon name="album" size={36} />
            {/if}
          </div>
          <div class="name">{a.name}</div>
          <div class="count">{nf.format(a.count)} item{a.count === 1 ? "" : "s"}</div>
        </button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .toolbar { display: flex; align-items: center; padding: 12px 20px; border-bottom: 1px solid var(--border); min-height: 59px; }
  h1 { margin: 0; font-size: 20px; font-weight: 600; }
  .spacer { flex: 1; }
  .scroll { flex: 1; overflow-y: auto; padding: 20px; }
  .cards { display: grid; grid-template-columns: repeat(auto-fill, minmax(190px, 1fr)); gap: 20px; }
  .card { background: none; border: 0; padding: 0; text-align: left; color: var(--text); }
  .cover {
    aspect-ratio: 1; border-radius: 10px; overflow: hidden;
    background: var(--panel-2); color: var(--muted);
    display: flex; align-items: center; justify-content: center;
    transition: transform 0.12s;
  }
  .card:hover .cover { transform: scale(1.02); }
  .cover img { width: 100%; height: 100%; object-fit: cover; }
  .name { margin-top: 8px; font-weight: 600; font-size: 14px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .count { font-size: 12px; color: var(--muted); }
  .empty { display: flex; flex-direction: column; align-items: center; justify-content: center; color: var(--muted); gap: 8px; padding: 80px 20px; text-align: center; }
  .empty h2 { margin: 8px 0 0; color: var(--text); font-weight: 500; font-size: 18px; }
  .empty p { margin: 0; max-width: 420px; line-height: 1.5; }
</style>
