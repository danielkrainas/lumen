<script lang="ts">
  import { open } from "@tauri-apps/plugin-dialog";
  import { api, nf, type Config } from "../api";
  import { app, toast, errorToast, refreshOverview, confirmDialog } from "../store.svelte";
  import Icon from "../components/Icon.svelte";

  const o = $derived(app.overview);
  let cfg = $state<Config | null>(null);
  $effect(() => {
    if (!cfg && app.overview) cfg = { ...app.overview.config };
  });

  async function addRoot() {
    const p = await open({ directory: true, title: "Add library folder" });
    if (!p || Array.isArray(p)) return;
    try {
      await api.addRoot(p);
      toast(`Added ${p} — scanning…`);
      refreshOverview();
    } catch (e) { errorToast(e); }
  }

  async function removeRoot(id: number, path: string) {
    const ok = await confirmDialog(
      "Remove library folder?",
      `${path} will be removed from Lumen's index (including tags and album membership for its items). Files on disk are not touched.`,
      "Remove",
      true,
    );
    if (!ok) return;
    try {
      await api.removeRoot(id);
      refreshOverview();
      app.libraryVersion++;
    } catch (e) { errorToast(e); }
  }

  async function save() {
    if (!cfg) return;
    try {
      const r = await api.saveConfig($state.snapshot(cfg));
      toast(r.restart_required ? "Saved — restart Lumen to use the new database/cache location" : "Settings saved");
      refreshOverview();
    } catch (e) { errorToast(e); }
  }

  async function pickPath(field: "db_path" | "cache_dir") {
    const p = await open({ directory: true, title: field === "db_path" ? "Folder for the database" : "Folder for the thumbnail cache" });
    if (!p || Array.isArray(p) || !cfg) return;
    cfg[field] = field === "db_path" ? `${p}/lumen.db` : p;
  }
</script>

<div class="toolbar"><h1>Settings</h1></div>

<div class="scroll">
  <section>
    <h2>Library folders</h2>
    <p class="hint">Lumen indexes these folders (recursively) and watches them for changes. Original files are never modified.</p>
    <ul class="roots">
      {#each o?.roots ?? [] as r (r.id)}
        <li>
          <Icon name="folder" size={18} />
          <div class="rp">
            <div class="path">{r.path}</div>
            <div class="muted">{nf.format(r.count)} items{r.available ? "" : " · not available (unmounted?)"}</div>
          </div>
          <button class="btn" onclick={() => api.rescan(r.id).then(() => toast("Rescanning…")).catch(errorToast)}><Icon name="refresh" size={14} /> Rescan</button>
          <button class="btn" onclick={() => removeRoot(r.id, r.path)}><Icon name="trash" size={14} /> Remove</button>
        </li>
      {:else}
        <li class="muted">No folders yet.</li>
      {/each}
    </ul>
    <button class="btn primary" onclick={addRoot}><Icon name="plus" size={14} /> Add folder…</button>
  </section>

  {#if cfg}
    <section>
      <h2>Import</h2>
      <label class="field">
        <span>Default folder structure</span>
        <input class="mono" bind:value={cfg.import_template} spellcheck="false" />
        <small class="muted">Default <code>%Y/%m/%d</code> → <code>2009/03/10/IMG_0001.JPG</code>. See the Import dialog for all placeholders.</small>
      </label>
      <label class="field">
        <span>Default destination</span>
        <select bind:value={cfg.import_target_root}>
          <option value={null}>Ask each time</option>
          {#each o?.roots ?? [] as r (r.id)}<option value={r.id}>{r.path}</option>{/each}
        </select>
      </label>
      <label class="check"><input type="checkbox" bind:checked={cfg.import_skip_duplicates} /> Skip files already in the library</label>
    </section>

    <section>
      <h2>Behaviour</h2>
      <label class="check"><input type="checkbox" bind:checked={cfg.watch_folders} /> Watch library folders for changes while Lumen is open</label>
    </section>

    <section>
      <h2>Storage</h2>
      <p class="hint">Leave empty to use the defaults. Changes take effect after restarting Lumen; existing data is not moved.</p>
      <label class="field">
        <span>Database file</span>
        <div class="row">
          <input class="mono" placeholder={o?.paths.db_path} bind:value={cfg.db_path} />
          <button class="btn" onclick={() => pickPath("db_path")}>Browse…</button>
        </div>
      </label>
      <label class="field">
        <span>Thumbnail cache</span>
        <div class="row">
          <input class="mono" placeholder={o?.paths.cache_dir} bind:value={cfg.cache_dir} />
          <button class="btn" onclick={() => pickPath("cache_dir")}>Browse…</button>
        </div>
      </label>
      <div class="muted small">Settings file: <code>{o?.paths.config_file}</code></div>
    </section>

    <div class="actions"><button class="btn primary" onclick={save}>Save settings</button></div>
  {/if}

  <section>
    <h2>About</h2>
    <dl>
      <dt>Items</dt><dd>{nf.format(o?.total ?? 0)} ({nf.format(o?.photos ?? 0)} photos, {nf.format(o?.videos ?? 0)} videos)</dd>
      <dt>ffmpeg</dt><dd>{o?.tools.ffmpeg ?? "not found — video thumbnails and HEIC previews disabled"}</dd>
      <dt>ffprobe</dt><dd>{o?.tools.ffprobe ?? "not found — video dates and durations unavailable"}</dd>
      <dt>Database</dt><dd class="mono">{o?.paths.db_path}</dd>
      <dt>Cache</dt><dd class="mono">{o?.paths.cache_dir}</dd>
    </dl>
    <button class="btn" onclick={() => api.rescan(null).then(() => toast("Rescanning all folders…")).catch(errorToast)}>
      <Icon name="refresh" size={14} /> Rescan everything
    </button>
  </section>
</div>

<style>
  .toolbar { display: flex; align-items: center; padding: 12px 20px; border-bottom: 1px solid var(--border); min-height: 59px; }
  h1 { margin: 0; font-size: 20px; font-weight: 600; }
  .scroll { flex: 1; overflow-y: auto; padding: 8px 28px 40px; max-width: 860px; }
  section { padding: 18px 0; border-bottom: 1px solid var(--border); display: flex; flex-direction: column; gap: 12px; }
  h2 { margin: 0; font-size: 15px; font-weight: 600; }
  section > .btn { align-self: flex-start; }
  .hint { margin: 0; color: var(--muted); font-size: 13px; line-height: 1.5; }
  .roots { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; }
  .roots li { display: flex; align-items: center; gap: 12px; background: var(--panel); border: 1px solid var(--border); border-radius: 8px; padding: 10px 12px; }
  .rp { flex: 1; min-width: 0; }
  .path { font-size: 14px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .field { display: flex; flex-direction: column; gap: 6px; font-size: 13px; }
  .field > span { color: var(--muted); }
  .row { display: flex; gap: 8px; }
  .row input { flex: 1; }
  .check { display: flex; align-items: center; gap: 8px; font-size: 13px; }
  .mono { font-family: ui-monospace, "JetBrains Mono", Menlo, monospace; font-size: 12px; }
  .muted { color: var(--muted); font-size: 12px; }
  .small { font-size: 12px; }
  code { color: var(--accent); }
  .actions { padding: 16px 0; }
  dl { display: grid; grid-template-columns: 100px 1fr; gap: 6px 12px; margin: 0; font-size: 13px; }
  dt { color: var(--muted); }
  dd { margin: 0; word-break: break-all; }
</style>
