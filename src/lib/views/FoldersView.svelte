<script lang="ts">
  // Mirrors the on-disk structure of each library folder.
  import { api, nf, type FolderInfo } from "../api";
  import { app, currentFilter, errorToast } from "../store.svelte";
  import MediaGrid from "../components/MediaGrid.svelte";
  import Toolbar from "../components/Toolbar.svelte";
  import Icon from "../components/Icon.svelte";

  interface Node { name: string; path: string; own: number; total: number; children: Node[] }

  let folders = $state<FolderInfo[]>([]);
  let expanded = $state<Record<string, boolean>>({});

  $effect(() => {
    void app.libraryVersion;
    api.folders().then((f) => (folders = f)).catch(errorToast);
  });

  const trees = $derived.by(() => {
    const roots = app.overview?.roots ?? [];
    return roots.map((r) => {
      const root: Node = { name: r.path, path: r.path, own: 0, total: 0, children: [] };
      const index = new Map<string, Node>([[r.path, root]]);
      const ensure = (path: string): Node => {
        let n = index.get(path);
        if (n) return n;
        const parentPath = path.slice(0, path.lastIndexOf("/"));
        const parent = parentPath.length >= r.path.length ? ensure(parentPath) : root;
        n = { name: path.slice(path.lastIndexOf("/") + 1), path, own: 0, total: 0, children: [] };
        parent.children.push(n);
        index.set(path, n);
        return n;
      };
      for (const f of folders) if (f.root_id === r.id) ensure(f.dir).own += f.count;
      const sum = (n: Node): number => {
        n.children.sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }));
        n.total = n.own + n.children.reduce((s, c) => s + sum(c), 0);
        return n.total;
      };
      sum(root);
      return root;
    });
  });

  const view = $derived(app.view.kind === "folders" ? app.view : null);
  const selectedDir = $derived(view?.dir ?? null);
  const recursive = $derived(view?.recursive ?? true);

  function select(path: string) {
    app.view = { kind: "folders", dir: path, recursive };
  }
  function toggle(path: string) {
    expanded[path] = !(expanded[path] ?? false);
  }
  const filter = $derived(currentFilter());
  const title = $derived(selectedDir ? selectedDir.split("/").pop() || selectedDir : "Folders");
</script>

{#snippet tree(n: Node, depth: number)}
  <div class="node" class:active={selectedDir === n.path} style:padding-left="{8 + depth * 14}px">
    {#if n.children.length}
      <button class="twisty" class:open={expanded[n.path] ?? depth === 0} onclick={() => toggle(n.path)} aria-label="Expand">
        <Icon name="right" size={14} />
      </button>
    {:else}
      <span class="twisty-space"></span>
    {/if}
    <button class="label" onclick={() => select(n.path)} title={n.path}>
      <Icon name="folder" size={15} />
      <span class="name">{n.name}</span>
      <span class="count">{nf.format(n.total)}</span>
    </button>
  </div>
  {#if n.children.length && (expanded[n.path] ?? depth === 0)}
    {#each n.children as c (c.path)}{@render tree(c, depth + 1)}{/each}
  {/if}
{/snippet}

<div class="layout">
  <aside class="tree">
    {#each trees as t (t.path)}
      {@render tree(t, 0)}
    {:else}
      <p class="muted">No library folders yet.</p>
    {/each}
  </aside>
  <div class="content">
    <Toolbar {title} grouping={true}>
      {#snippet actions()}
        {#if selectedDir}
          <label class="sub">
            <input type="checkbox" checked={recursive} onchange={(e) => (app.view = { kind: "folders", dir: selectedDir, recursive: (e.target as HTMLInputElement).checked })} />
            Include subfolders
          </label>
        {/if}
      {/snippet}
    </Toolbar>
    {#if selectedDir}
      <MediaGrid {filter} groupBy={app.groupBy} emptyTitle="No photos in this folder" />
    {:else}
      <div class="pick"><Icon name="folder" size={44} /><p>Choose a folder on the left.</p></div>
    {/if}
  </div>
</div>

<style>
  .layout { flex: 1; display: flex; min-height: 0; }
  .tree { width: 280px; flex-shrink: 0; border-right: 1px solid var(--border); overflow: auto; padding: 10px 6px; }
  .content { flex: 1; display: flex; flex-direction: column; min-width: 0; }
  .node { display: flex; align-items: center; border-radius: 6px; }
  .node.active { background: var(--accent-soft); }
  .node.active .label { color: var(--accent); font-weight: 600; }
  .twisty, .twisty-space { width: 20px; height: 20px; flex-shrink: 0; }
  .twisty { background: none; border: 0; color: var(--muted); padding: 0; display: flex; align-items: center; justify-content: center; transition: transform 0.1s; }
  .twisty.open { transform: rotate(90deg); }
  .label { flex: 1; min-width: 0; display: flex; align-items: center; gap: 7px; background: none; border: 0; color: var(--text); padding: 5px 6px; font-size: 13px; text-align: left; }
  .node:hover { background: var(--hover); }
  .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .count { font-size: 11px; color: var(--muted); }
  .sub { display: flex; align-items: center; gap: 6px; font-size: 13px; color: var(--muted); }
  .pick { flex: 1; display: flex; flex-direction: column; align-items: center; justify-content: center; color: var(--muted); }
  .muted { color: var(--muted); padding: 8px; font-size: 13px; }
</style>
