<script lang="ts">
  // Small dialogs: tag assignment, album picker, prompt, confirm.
  import { api, thumbUrl } from "../api";
  import { app, toast, errorToast, refreshAlbums, refreshTags, selection } from "../store.svelte";
  import Modal from "./Modal.svelte";
  import ImportDialog from "./ImportDialog.svelte";
  import Icon from "./Icon.svelte";

  const d = $derived(app.dialog);
  function close() { app.dialog = null; }

  // --- tags ---
  let tagText = $state("");
  async function applyTags(ids: number[], names: string[]) {
    const clean = names.map((n) => n.trim()).filter(Boolean);
    if (!clean.length) return;
    try {
      await api.addTags(ids, clean);
      toast(`Tagged ${ids.length} item${ids.length === 1 ? "" : "s"} with ${clean.join(", ")}`);
      tagText = "";
      selection.clear();
      refreshTags();
      close();
    } catch (e) { errorToast(e); }
  }

  // --- album picker ---
  let newAlbum = $state("");
  async function addTo(albumId: number, ids: number[]) {
    try {
      const n = await api.addToAlbum(albumId, ids);
      const name = app.albums.find((a) => a.id === albumId)?.name;
      toast(`Added ${n} item${n === 1 ? "" : "s"} to “${name}”`);
      selection.clear();
      refreshAlbums();
      close();
    } catch (e) { errorToast(e); }
  }
  async function createWith(ids: number[]) {
    if (!newAlbum.trim()) return;
    try {
      await api.createAlbum(newAlbum, ids);
      toast(`Created “${newAlbum.trim()}”`);
      newAlbum = "";
      selection.clear();
      refreshAlbums();
      close();
    } catch (e) { errorToast(e); }
  }

  // --- prompt ---
  let promptValue = $state("");
  $effect(() => { if (d?.kind === "prompt") promptValue = d.value; });
</script>

{#if d?.kind === "import"}
  {#key d}<ImportDialog initialSources={d.sources ?? []} />{/key}
{:else if d?.kind === "tags"}
  {@const ids = d.ids}
  <Modal title="Tag {ids.length} item{ids.length === 1 ? '' : 's'}" onclose={close}>
    <form onsubmit={(e) => { e.preventDefault(); applyTags(ids, tagText.split(",")); }}>
      <!-- svelte-ignore a11y_autofocus -->
      <input autofocus placeholder="New tags, comma separated" bind:value={tagText} style="width: 100%" />
    </form>
    {#if app.tags.length}
      <p class="muted">Or pick an existing tag:</p>
      <div class="chips">
        {#each app.tags as t (t.id)}
          <button class="chip" onclick={() => applyTags(ids, [t.name])}>{t.name} <span class="muted">{t.count}</span></button>
        {/each}
      </div>
    {/if}
    {#snippet footer()}
      <button class="btn" onclick={close}>Cancel</button>
      <button class="btn primary" disabled={!tagText.trim()} onclick={() => applyTags(ids, tagText.split(","))}>Add tags</button>
    {/snippet}
  </Modal>
{:else if d?.kind === "album-picker"}
  {@const ids = d.ids}
  <Modal title="Add {ids.length} item{ids.length === 1 ? '' : 's'} to album" onclose={close}>
    <form class="new" onsubmit={(e) => { e.preventDefault(); createWith(ids); }}>
      <input placeholder="New album name" bind:value={newAlbum} />
      <button class="btn primary" disabled={!newAlbum.trim()}><Icon name="plus" size={14} /> Create</button>
    </form>
    <ul class="albums">
      {#each app.albums as a (a.id)}
        <li>
          <button onclick={() => addTo(a.id, ids)}>
            {#if a.cover_id}<img src={thumbUrl(a.cover_id, "s", a.cover_mtime ?? 0)} alt="" />{:else}<span class="ph"><Icon name="album" size={16} /></span>{/if}
            <span class="name">{a.name}</span>
            <span class="muted">{a.count}</span>
          </button>
        </li>
      {/each}
    </ul>
  </Modal>
{:else if d?.kind === "prompt"}
  {@const p = d}
  <Modal title={p.title} onclose={() => { p.resolve(null); close(); }} width={400}>
    <form id="prompt-form" onsubmit={(e) => { e.preventDefault(); if (promptValue.trim()) { p.resolve(promptValue.trim()); close(); } }}>
      <label class="field">
        <span>{p.label}</span>
        <!-- svelte-ignore a11y_autofocus -->
        <input autofocus bind:value={promptValue} />
      </label>
    </form>
    {#snippet footer()}
      <button class="btn" onclick={() => { p.resolve(null); close(); }}>Cancel</button>
      <button class="btn primary" type="submit" form="prompt-form" disabled={!promptValue.trim()}>{p.confirm}</button>
    {/snippet}
  </Modal>
{:else if d?.kind === "confirm"}
  {@const c = d}
  <Modal title={c.title} onclose={() => { c.resolve(false); close(); }} width={420}>
    <p class="msg">{c.message}</p>
    {#snippet footer()}
      <button class="btn" onclick={() => { c.resolve(false); close(); }}>Cancel</button>
      <button class="btn primary" class:danger={c.danger} onclick={() => { c.resolve(true); close(); }}>{c.confirm}</button>
    {/snippet}
  </Modal>
{/if}

<style>
  .muted { color: var(--muted); font-size: 12px; }
  .chips { display: flex; flex-wrap: wrap; gap: 6px; }
  .chip { background: var(--panel-2); border: 1px solid var(--border); color: var(--text); border-radius: 14px; padding: 4px 10px; font-size: 12px; }
  .chip:hover { border-color: var(--accent); }
  .new { display: flex; gap: 8px; margin-bottom: 12px; }
  .new input { flex: 1; }
  .albums { list-style: none; margin: 0; padding: 0; max-height: 360px; overflow-y: auto; }
  .albums button {
    width: 100%; display: flex; align-items: center; gap: 12px;
    background: none; border: 0; color: var(--text); padding: 6px 8px; border-radius: 8px; text-align: left;
  }
  .albums button:hover { background: var(--hover); }
  .albums img, .ph { width: 40px; height: 40px; border-radius: 6px; object-fit: cover; }
  .ph { background: var(--panel-2); display: flex; align-items: center; justify-content: center; color: var(--muted); }
  .name { flex: 1; }
  .field { display: flex; flex-direction: column; gap: 6px; font-size: 13px; color: var(--muted); }
  .msg { line-height: 1.5; margin: 0; }
</style>
