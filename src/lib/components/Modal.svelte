<script lang="ts">
  import type { Snippet } from "svelte";
  import Icon from "./Icon.svelte";

  let { title, onclose, children, footer, width = 480 }: {
    title: string; onclose: () => void; children: Snippet; footer?: Snippet; width?: number;
  } = $props();
</script>

<svelte:window onkeydown={(e) => { if (e.key === "Escape") { e.stopPropagation(); onclose(); } }} />

<div class="overlay" role="presentation" onclick={(e) => { if (e.target === e.currentTarget) onclose(); }}>
  <div class="modal" style:width="{width}px" role="dialog" aria-modal="true" aria-label={title}>
    <header>
      <h2>{title}</h2>
      <button class="close" onclick={onclose} aria-label="Close"><Icon name="x" size={18} /></button>
    </header>
    <div class="body">{@render children()}</div>
    {#if footer}<footer>{@render footer()}</footer>{/if}
  </div>
</div>

<style>
  .overlay {
    position: fixed; inset: 0; z-index: 100;
    background: rgba(0,0,0,0.55);
    display: flex; align-items: center; justify-content: center;
    animation: fade 0.12s ease;
  }
  .modal {
    max-width: calc(100vw - 40px); max-height: calc(100vh - 60px);
    background: var(--panel); border: 1px solid var(--border); border-radius: 12px;
    box-shadow: 0 20px 60px rgba(0,0,0,0.6);
    display: flex; flex-direction: column;
  }
  header { display: flex; align-items: center; padding: 16px 20px 8px; }
  h2 { margin: 0; font-size: 17px; font-weight: 600; flex: 1; }
  .close { background: none; border: 0; color: var(--muted); padding: 4px; border-radius: 50%; display: flex; }
  .close:hover { background: var(--hover); color: var(--text); }
  .body { padding: 8px 20px 16px; overflow-y: auto; }
  footer { display: flex; justify-content: flex-end; gap: 8px; padding: 12px 20px 16px; border-top: 1px solid var(--border); }
  @keyframes fade { from { opacity: 0; } }
</style>
