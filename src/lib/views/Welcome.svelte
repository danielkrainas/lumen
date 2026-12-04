<script lang="ts">
  import { open } from "@tauri-apps/plugin-dialog";
  import { api } from "../api";
  import { app, toast, errorToast, refreshOverview } from "../store.svelte";
  import Icon from "../components/Icon.svelte";

  const pictures = $derived(app.overview?.pictures_dir);

  async function add(path: string) {
    try {
      await api.addRoot(path);
      toast(`Scanning ${path}…`);
      refreshOverview();
    } catch (e) { errorToast(e); }
  }

  async function choose() {
    const p = await open({ directory: true, title: "Choose a folder with photos" });
    if (p && !Array.isArray(p)) add(p);
  }
</script>

<div class="welcome">
  <svg viewBox="0 0 1024 1024" width="96" height="96" aria-hidden="true">
    <rect x="64" y="64" width="896" height="896" rx="200" fill="#1f2937" />
    <circle cx="620" cy="390" r="130" fill="#fbbf24" />
    <path d="M150 790 L400 470 L560 660 L660 560 L874 790 Z" fill="#60a5fa" />
    <path d="M150 790 L400 470 L520 625 L430 790 Z" fill="#3b82f6" />
  </svg>
  <h1>Welcome to Lumen</h1>
  <p>Your photos and videos, organized — right where they already are. Nothing leaves this computer.</p>
  <div class="actions">
    {#if pictures}
      <button class="btn primary big" onclick={() => add(pictures!)}><Icon name="image" size={18} /> Use {pictures.replace(/^\/home\/[^/]+/, "~")}</button>
    {/if}
    <button class="btn big" class:primary={!pictures} onclick={choose}><Icon name="folder" size={18} /> Choose a folder…</button>
    <button class="btn big" onclick={() => (app.dialog = { kind: "import" })}><Icon name="import" size={18} /> Import from a card or phone…</button>
  </div>
  <p class="small">You can add more folders later in Settings. Lumen never modifies your original files.</p>
</div>

<style>
  .welcome { flex: 1; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 14px; padding: 40px; text-align: center; }
  h1 { margin: 10px 0 0; font-size: 28px; font-weight: 650; }
  p { margin: 0; color: var(--muted); max-width: 460px; line-height: 1.55; }
  .actions { display: flex; flex-direction: column; gap: 10px; margin: 14px 0; min-width: 320px; }
  .big { padding: 11px 18px; font-size: 14px; justify-content: center; }
  .small { font-size: 12px; }
</style>
