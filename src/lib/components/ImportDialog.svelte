<script lang="ts">
  import { open } from "@tauri-apps/plugin-dialog";
  import { api, formatBytes, nf, type Device, type ImportPreview } from "../api";
  import { app, toast, errorToast, refreshOverview } from "../store.svelte";
  import Modal from "./Modal.svelte";
  import Icon from "./Icon.svelte";

  let { initialSources = [] }: { initialSources?: string[] } = $props();

  const cfg = app.overview?.config;
  const roots = $derived(app.overview?.roots ?? []);

  // svelte-ignore state_referenced_locally
  let sources = $state<string[]>([...initialSources]);
  let mode = $state<"copy" | "in_place">("copy");
  let rootId = $state<number | null>(cfg?.import_target_root ?? app.overview?.roots[0]?.id ?? null);
  let template = $state(cfg?.import_template || "%Y/%m/%d");
  let skipDuplicates = $state(cfg?.import_skip_duplicates ?? true);
  let devices = $state<Device[]>([]);
  let preview = $state<ImportPreview | null>(null);
  let previewing = $state(false);
  let starting = $state(false);

  api.devices().then((d) => (devices = d)).catch(() => {});

  // Live preview of where files will go.
  let timer: ReturnType<typeof setTimeout> | undefined;
  let previewGen = 0;
  $effect(() => {
    const req = { sources: [...sources], root_id: rootId, template, mode, skip_duplicates: skipDuplicates };
    clearTimeout(timer);
    if (!req.sources.length) { preview = null; return; }
    const gen = ++previewGen;
    timer = setTimeout(async () => {
      previewing = true;
      try {
        const p = await api.importPreview(req);
        if (gen === previewGen) preview = p;
      } catch (e) {
        if (gen === previewGen) errorToast(e);
      } finally {
        if (gen === previewGen) previewing = false;
      }
    }, 350);
  });

  async function addFolder() {
    const picked = await open({ directory: true, multiple: true, title: "Choose folders to import" });
    if (!picked) return;
    for (const p of Array.isArray(picked) ? picked : [picked]) if (!sources.includes(p)) sources.push(p);
  }

  function addDevice(d: Device) {
    if (!sources.includes(d.path)) sources.push(d.path);
  }

  async function start() {
    starting = true;
    try {
      await api.startImport({ sources, root_id: rootId, template, mode, skip_duplicates: skipDuplicates });
      if (mode === "in_place") toast(`Added ${sources.length} folder${sources.length === 1 ? "" : "s"} to the library`);
      else toast(`Importing ${nf.format(preview?.total ?? 0)} items…`);
      refreshOverview();
      app.dialog = null;
    } catch (e) {
      errorToast(e);
    } finally {
      starting = false;
    }
  }

  const placeholders: [string, string][] = [
    ["%Y", "year"], ["%m", "month"], ["%d", "day"], ["%H", "hour"], ["%M", "minute"], ["%S", "second"],
    ["%B", "month name"], ["%b", "short month"], ["%y", "2-digit year"], ["%f", "file name"], ["%e", "extension"],
    ["%F", "name.ext"], ["%t", "Photos/Videos"],
  ];
  const presets = ["%Y/%m/%d", "%Y/%m", "%Y/%Y-%m-%d", "%Y/%m - %B", "%t/%Y/%m", "%Y/%m/%Y%m%d_%H%M%S_%f"];

  const canStart = $derived(sources.length > 0 && (mode === "in_place" || rootId != null) && !starting);

  function shorten(p: string, root: string | undefined) {
    return root && p.startsWith(root) ? p.slice(root.length + 1) : p;
  }
  const rootPath = $derived(roots.find((r) => r.id === rootId)?.path);
</script>

<Modal title="Import photos & videos" onclose={() => (app.dialog = null)} width={640}>
  <section>
    <h3>From</h3>
    {#if devices.length}
      <div class="devices">
        {#each devices as d (d.path)}
          <button class="device" onclick={() => addDevice(d)} title={d.path}>
            <Icon name={d.kind === "phone" ? "phone" : "drive"} size={16} /> {d.name}
          </button>
        {/each}
      </div>
    {/if}
    <ul class="sources">
      {#each sources as s, i (s)}
        <li>
          <Icon name="folder" size={15} />
          <span class="path">{s}</span>
          <button class="x" onclick={() => sources.splice(i, 1)} aria-label="Remove"><Icon name="x" size={14} /></button>
        </li>
      {:else}
        <li class="muted">Choose a folder, SD card or phone — or drop folders onto the window.</li>
      {/each}
    </ul>
    <button class="btn" onclick={addFolder}><Icon name="plus" size={14} /> Add folder…</button>
  </section>

  <section>
    <h3>How</h3>
    <label class="radio">
      <input type="radio" bind:group={mode} value="copy" />
      <span><strong>Copy into library</strong><br /><span class="muted">Files are copied and organized by date. Originals are left untouched.</span></span>
    </label>
    <label class="radio">
      <input type="radio" bind:group={mode} value="in_place" />
      <span><strong>Leave in place</strong><br /><span class="muted">Index the folders where they are (adds them as library folders).</span></span>
    </label>
  </section>

  {#if mode === "copy"}
    <section>
      <h3>To</h3>
      {#if roots.length}
        <select bind:value={rootId}>
          {#each roots as r (r.id)}<option value={r.id}>{r.path}</option>{/each}
        </select>
      {:else}
        <p class="warn">Add a library folder first (Settings → Library folders).</p>
      {/if}

      <label class="field">
        <span>Folder structure</span>
        <input bind:value={template} spellcheck="false" class="mono" />
      </label>
      <div class="presets">
        {#each presets as p (p)}
          <button class="preset" class:on={template === p} onclick={() => (template = p)}>{p}</button>
        {/each}
      </div>
      <details>
        <summary>Placeholders</summary>
        <div class="ph">
          {#each placeholders as [k, d] (k)}
            <button class="chip" onclick={() => (template += k)} title="Append"><code>{k}</code> {d}</button>
          {/each}
        </div>
        <p class="muted small">
          Without <code>%f</code>/<code>%F</code> the template names folders and the original filename is kept.
          Files with no EXIF date use the file's modified time. Name collisions get a “ (1)” suffix.
        </p>
      </details>

      <label class="check">
        <input type="checkbox" bind:checked={skipDuplicates} /> Skip files already in the library
      </label>
    </section>
  {/if}

  {#if sources.length}
    <section class="preview">
      {#if previewing && !preview}
        <span class="muted">Looking for photos and videos…</span>
      {:else if preview}
        <div class="summary">
          <strong>{nf.format(preview.total)}</strong> items found
          <span class="muted">· {nf.format(preview.photos)} photos · {nf.format(preview.videos)} videos · {formatBytes(preview.bytes)}</span>
          {#if previewing}<span class="muted"> · updating…</span>{/if}
        </div>
        {#if mode === "copy" && preview.samples.length}
          <table>
            <tbody>
              {#each preview.samples as [src, dest] (src)}
                <tr>
                  <td class="src" title={src}>{src.split("/").pop()}</td>
                  <td class="arrow">→</td>
                  <td class="dest mono" title={dest}>{shorten(dest, rootPath)}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        {/if}
      {/if}
    </section>
  {/if}

  {#snippet footer()}
    <button class="btn" onclick={() => (app.dialog = null)}>Cancel</button>
    <button class="btn primary" disabled={!canStart} onclick={start}>
      {mode === "copy" ? "Import" : "Add to library"}
    </button>
  {/snippet}
</Modal>

<style>
  section { margin-bottom: 18px; }
  h3 { margin: 0 0 8px; font-size: 12px; text-transform: uppercase; letter-spacing: 0.07em; color: var(--muted); font-weight: 600; }
  .devices { display: flex; flex-wrap: wrap; gap: 6px; margin-bottom: 8px; }
  .device { display: inline-flex; align-items: center; gap: 6px; background: var(--panel-2); border: 1px solid var(--border); color: var(--text); border-radius: 16px; padding: 5px 12px; font-size: 13px; }
  .device:hover { border-color: var(--accent); }
  .sources { list-style: none; padding: 0; margin: 0 0 8px; display: flex; flex-direction: column; gap: 4px; }
  .sources li { display: flex; align-items: center; gap: 8px; font-size: 13px; background: var(--panel-2); border-radius: 6px; padding: 6px 10px; }
  .sources li.muted { background: none; padding: 4px 0; }
  .path { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .x { background: none; border: 0; color: var(--muted); display: flex; padding: 2px; }
  .radio { display: flex; gap: 10px; align-items: flex-start; padding: 6px 0; font-size: 13px; line-height: 1.45; cursor: pointer; }
  .radio input { margin-top: 3px; }
  select { width: 100%; margin-bottom: 12px; }
  .field { display: flex; flex-direction: column; gap: 4px; font-size: 12px; color: var(--muted); }
  .mono { font-family: ui-monospace, "JetBrains Mono", Menlo, monospace; }
  .presets { display: flex; flex-wrap: wrap; gap: 6px; margin: 8px 0; }
  .preset { background: none; border: 1px solid var(--border); color: var(--muted); border-radius: 12px; padding: 2px 9px; font-size: 11px; font-family: ui-monospace, monospace; }
  .preset.on { border-color: var(--accent); color: var(--accent); }
  details { font-size: 13px; margin: 6px 0 10px; }
  summary { cursor: pointer; color: var(--muted); font-size: 12px; }
  .ph { display: flex; flex-wrap: wrap; gap: 5px; margin-top: 8px; }
  .chip { background: var(--panel-2); border: 1px solid var(--border); color: var(--text); border-radius: 10px; padding: 2px 8px; font-size: 11px; }
  code { color: var(--accent); }
  .small { font-size: 12px; line-height: 1.5; }
  .check { display: flex; align-items: center; gap: 8px; font-size: 13px; }
  .preview { background: var(--panel-2); border-radius: 8px; padding: 10px 12px; font-size: 13px; }
  .summary { margin-bottom: 6px; }
  table { width: 100%; border-collapse: collapse; font-size: 12px; table-layout: fixed; }
  td { padding: 2px 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .src { width: 34%; color: var(--muted); }
  .arrow { width: 22px; text-align: center; color: var(--muted); }
  .muted { color: var(--muted); }
  .warn { color: var(--warn); font-size: 13px; }
</style>
