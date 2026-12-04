<script lang="ts">
  import { api, nf, formatBytes, formatTaken, thumbUrl, type Duplicates } from "../api";
  import { app, errorToast } from "../store.svelte";
  import Icon from "../components/Icon.svelte";

  const PAGE = 50;
  let data = $state<Duplicates | null>(null);
  let loadingMore = $state(false);

  $effect(() => {
    void app.libraryVersion;
    api.duplicates(0, PAGE).then((d) => (data = d)).catch(errorToast);
  });

  async function more() {
    if (!data) return;
    loadingMore = true;
    try {
      const next = await api.duplicates(data.groups.length, PAGE);
      data.groups.push(...next.groups);
    } catch (e) { errorToast(e); } finally { loadingMore = false; }
  }
</script>

<div class="toolbar">
  <h1>Duplicates</h1>
  {#if data && data.total_groups}
    <span class="muted">{nf.format(data.total_groups)} set{data.total_groups === 1 ? "" : "s"} · {formatBytes(data.wasted_bytes)} in extra copies</span>
  {/if}
</div>

<div class="scroll">
  {#if data && data.groups.length === 0}
    <div class="empty">
      <Icon name="copy" size={48} />
      <h2>No duplicates found</h2>
      <p>Files with identical content in different places show up here. Lumen never deletes files — use “Show in folder” to tidy up.</p>
    </div>
  {:else if data}
    <p class="note">Identical files (same size and content fingerprint). Lumen doesn't delete anything; open the folder to decide which copy to keep.</p>
    {#each data.groups as g (g.hash)}
      <div class="group">
        <div class="ghead">{g.items.length} copies · {formatBytes(g.size)} each</div>
        <div class="items">
          {#each g.items as it (it.id)}
            <div class="item">
              <img src={thumbUrl(it.id, "s", it.mtime)} alt="" />
              <div class="info">
                <div class="path" title={it.path}><strong>{it.path.split("/").pop()}</strong></div>
                <div class="dir muted" title={it.path}>{it.path.slice(0, it.path.lastIndexOf("/"))}</div>
                <div class="muted">{formatTaken(it.taken_at)}{it.width ? ` · ${it.width}×${it.height}` : ""}</div>
                <button class="link" onclick={() => api.reveal(it.id).catch(errorToast)}>Show in folder</button>
              </div>
            </div>
          {/each}
        </div>
      </div>
    {/each}
    {#if data.groups.length < data.total_groups}
      <div class="more"><button class="btn" disabled={loadingMore} onclick={more}>Load more</button></div>
    {/if}
  {/if}
</div>

<style>
  .toolbar { display: flex; align-items: center; gap: 16px; padding: 12px 20px; border-bottom: 1px solid var(--border); min-height: 59px; }
  h1 { margin: 0; font-size: 20px; font-weight: 600; }
  .scroll { flex: 1; overflow-y: auto; padding: 16px 20px; }
  .note { color: var(--muted); font-size: 13px; margin: 0 0 16px; }
  .group { background: var(--panel); border: 1px solid var(--border); border-radius: 10px; padding: 12px; margin-bottom: 12px; }
  .ghead { font-size: 12px; color: var(--muted); margin-bottom: 8px; }
  .items { display: grid; grid-template-columns: repeat(auto-fill, minmax(320px, 1fr)); gap: 10px; }
  .item { display: flex; gap: 10px; align-items: center; min-width: 0; }
  .item img { width: 72px; height: 72px; object-fit: cover; border-radius: 6px; background: var(--panel-2); flex-shrink: 0; }
  .info { min-width: 0; font-size: 13px; }
  .path, .dir { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .muted { color: var(--muted); font-size: 12px; }
  .link { background: none; border: 0; color: var(--accent); padding: 0; font-size: 12px; }
  .more { text-align: center; padding: 12px; }
  .empty { display: flex; flex-direction: column; align-items: center; color: var(--muted); gap: 8px; padding: 80px 20px; text-align: center; }
  .empty h2 { margin: 8px 0 0; color: var(--text); font-weight: 500; font-size: 18px; }
  .empty p { margin: 0; max-width: 460px; line-height: 1.5; }
</style>
