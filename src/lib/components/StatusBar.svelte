<script lang="ts">
  import { api, nf } from "../api";
  import { app, errorToast } from "../store.svelte";
  import Icon from "./Icon.svelte";

  const scan = $derived(app.scan);
  const imp = $derived(app.import);
  const o = $derived(app.overview);
  const pct = (a: number, b: number) => (b > 0 ? Math.min(100, Math.round((a / b) * 100)) : 0);
</script>

<footer>
  {#if o}
    <span class="stat">{nf.format(o.photos)} photos · {nf.format(o.videos)} videos</span>
  {/if}

  {#if scan?.running}
    <span class="job">
      <span class="spinner"></span>
      {scan.phase}{scan.total ? ` ${nf.format(scan.done)} / ${nf.format(scan.total)}` : "…"}
      {#if scan.total}<span class="progress"><span style:width="{pct(scan.done, scan.total)}%"></span></span>{/if}
    </span>
  {:else if scan?.message}
    <span class="job warn"><Icon name="alert" size={13} /> {scan.message}</span>
  {/if}

  {#if imp?.running}
    <span class="job">
      <span class="spinner"></span>
      Importing {nf.format(imp.done)} / {nf.format(imp.total)}
      <span class="progress"><span style:width="{pct(imp.done, imp.total)}%"></span></span>
      <button class="link" onclick={() => api.cancelImport().catch(errorToast)}>Cancel</button>
    </span>
  {/if}

  {#if app.thumbsPending > 0}
    <span class="job"><span class="spinner"></span> Generating thumbnails · {nf.format(app.thumbsPending)} left</span>
  {/if}

  <span class="spacer"></span>
  {#if o && !o.tools.ffmpeg}
    <span class="warn" title="Install ffmpeg for video thumbnails and HEIC support">ffmpeg not found — video thumbnails disabled</span>
  {/if}
</footer>

<style>
  footer {
    display: flex; align-items: center; gap: 18px;
    padding: 5px 16px;
    border-top: 1px solid var(--border);
    background: var(--panel);
    font-size: 12px; color: var(--muted);
    min-height: 28px;
  }
  .job { display: inline-flex; align-items: center; gap: 7px; color: var(--text); }
  .warn { color: var(--warn); display: inline-flex; align-items: center; gap: 5px; }
  .spacer { flex: 1; }
  .progress { width: 90px; height: 4px; background: var(--panel-2); border-radius: 2px; overflow: hidden; display: inline-block; }
  .progress span { display: block; height: 100%; background: var(--accent); transition: width 0.2s; }
  .spinner {
    width: 11px; height: 11px; border-radius: 50%;
    border: 2px solid var(--accent); border-right-color: transparent;
    animation: spin 0.8s linear infinite;
  }
  .link { background: none; border: 0; color: var(--accent); padding: 0; font-size: 12px; }
  @keyframes spin { to { transform: rotate(360deg); } }
</style>
