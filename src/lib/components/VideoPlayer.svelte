<script lang="ts" module>
  // Extensions that needed conversion this session: later files of the same
  // type skip the failed direct attempt.
  const preferStream = new Set<string>();
</script>

<script lang="ts">
  import { untrack } from "svelte";
  import { api, streamUrl, thumbUrl, videoUrl, formatDuration } from "../api";
  import { app, errorToast } from "../store.svelte";
  import Icon from "./Icon.svelte";

  type Mode = "direct" | "stream" | "failed";

  let {
    id, mtime, filename, duration = null, expectVideo = true, mode = $bindable("direct"),
  }: {
    id: number; mtime: number; filename: string;
    /** Known length in seconds (from the index), for the converted stream's seek bar. */
    duration?: number | null;
    /** The index says this file has a picture: a 0×0 video means "decoded audio only". */
    expectVideo?: boolean;
    mode?: Mode;
  } = $props();

  const ext = $derived(filename.split(".").pop()?.toLowerCase() ?? "");
  const canConvert = $derived(!!app.overview?.tools.ffmpeg);

  let el: HTMLVideoElement | undefined = $state();
  let wrap: HTMLDivElement | undefined = $state();
  let streamStart = $state(0);
  let current = $state(0); // seconds since the start of the *file*
  let paused = $state(false);
  let muted = $state(false);
  let volume = $state(1);
  let buffering = $state(true);
  let scrubbing = $state<number | null>(null);
  let streamDuration = $state<number | null>(null);

  // Decide the starting mode before the first render (the viewer re-mounts the player per item).
  untrack(() => {
    if (mode === "direct" && preferStream.has(ext) && canConvert) mode = "stream";
  });

  const src = $derived(
    mode === "stream" ? streamUrl(id, streamStart, mtime) ?? "" : mode === "direct" ? videoUrl(id, mtime) : "",
  );
  const total = $derived(duration ?? (streamDuration != null ? streamStart + streamDuration : null));

  /**
   * Switch from direct playback to the converted stream, resuming where we were.
   * `remember`: direct playback failed, so convert this file type straight away
   * for the rest of the session (not for a manual switch).
   */
  export function convert(remember = false) {
    if (mode !== "direct") return;
    if (!canConvert || !streamUrl(id, 0, mtime)) { mode = "failed"; return; }
    if (remember) preferStream.add(ext);
    const t = el?.currentTime ?? 0;
    streamStart = t > 0.5 && (!duration || t < duration - 1) ? t : 0;
    buffering = true;
    mode = "stream";
  }

  function onError() {
    if (mode === "direct") convert(true);
    else if (mode === "stream") mode = "failed";
  }

  function onMetadata() {
    if (el && Number.isFinite(el.duration)) streamDuration = el.duration;
    // Some formats "play" with the video track silently dropped.
    if (mode === "direct" && expectVideo && el && el.videoWidth === 0) convert(true);
  }

  // Watchdog for direct playback: unsupported media often neither errors nor
  // plays: it never loads, or stalls a moment in.
  $effect(() => {
    if (mode !== "direct") return;
    const mounted = performance.now();
    let lastT = -1;
    let lastChange = mounted;
    const timer = setInterval(() => {
      if (!el) return;
      const now = performance.now();
      if (el.readyState < 1 && now - mounted > 8000) return convert(true);
      if (el.paused || el.ended) { lastChange = now; return; }
      if (el.currentTime !== lastT) { lastT = el.currentTime; lastChange = now; }
      else if (now - lastChange > 4000 && el.readyState < 3) convert(true);
      else if (expectVideo && el.readyState >= 1 && el.videoWidth === 0 && el.currentTime > 1) convert(true);
    }, 1000);
    return () => clearInterval(timer);
  });

  // --- converted-stream controls ---------------------------------------------
  function togglePlay() {
    if (!el) return;
    if (el.paused) el.play().catch(() => {}); else el.pause();
  }

  function seekTo(t: number) {
    const max = total ? Math.max(0, total - 0.5) : t;
    streamStart = Math.min(Math.max(0, t), max);
    current = streamStart;
    buffering = true;
  }

  function toggleFullscreen() {
    if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
    else wrap?.requestFullscreen().catch(() => {});
  }

  function onKey(e: KeyboardEvent) {
    const t = e.target;
    if (t instanceof HTMLElement && t.closest("input, textarea, button, select")) return;
    if (mode === "direct" && t instanceof HTMLVideoElement) return; // native controls handle it
    if (e.key === " " || e.key === "k") { togglePlay(); e.preventDefault(); }
    else if (mode === "stream" && (e.key === "j" || e.key === "l")) {
      seekTo(current + (e.key === "l" ? 10 : -10));
      e.preventDefault();
    }
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="player" class:paused bind:this={wrap}>
  {#if mode === "failed"}
    <div class="fallback">
      <img src={thumbUrl(id, "l", mtime)} alt="" />
      <div class="msg">
        <p>This video can't be played inside Lumen.</p>
        {#if !canConvert}<p class="hint">Install ffmpeg and Lumen can convert it while it plays.</p>{/if}
        <button class="btn primary" onclick={() => api.openExternal(id).catch(errorToast)}>
          <Icon name="external" size={16} /> Open in system player
        </button>
      </div>
    </div>
  {:else}
    {#key src}
      <!-- svelte-ignore a11y_media_has_caption -->
      <video
        bind:this={el}
        {src}
        poster={streamStart === 0 ? thumbUrl(id, "l", mtime) : undefined}
        controls={mode === "direct"}
        autoplay
        bind:paused
        bind:muted
        bind:volume
        onerror={onError}
        onloadedmetadata={onMetadata}
        ontimeupdate={() => { if (el) current = streamStart + el.currentTime; }}
        onwaiting={() => (buffering = true)}
        onplaying={() => (buffering = false)}
        oncanplay={() => (buffering = false)}
        onclick={() => mode === "stream" && togglePlay()}
      ></video>
    {/key}

    {#if mode === "stream"}
      {#if buffering}
        <div class="spinner" aria-live="polite"><span></span>Converting video…</div>
      {/if}
      <div class="bar">
        <button class="ctl" onclick={togglePlay} title={paused ? "Play (Space)" : "Pause (Space)"}>
          <Icon name={paused ? "play" : "pause"} size={18} fill />
        </button>
        <span class="time">
          {formatDuration(scrubbing ?? current)}{#if total} / {formatDuration(total)}{/if}
        </span>
        <input
          class="seek"
          type="range"
          min="0"
          max={total ?? 0}
          step="0.1"
          disabled={!total}
          value={scrubbing ?? current}
          oninput={(e) => (scrubbing = e.currentTarget.valueAsNumber)}
          onchange={(e) => { scrubbing = null; seekTo(e.currentTarget.valueAsNumber); }}
          aria-label="Seek"
        />
        <button class="ctl" onclick={() => (muted = !muted)} title={muted ? "Unmute" : "Mute"}>
          <Icon name={muted || volume === 0 ? "mute" : "volume"} size={18} />
        </button>
        <input class="vol" type="range" min="0" max="1" step="0.05" bind:value={volume} aria-label="Volume" />
        <span class="badge" title="This format isn't supported by the webview, so ffmpeg converts it while it plays">
          Converted
        </span>
        <button class="ctl" onclick={toggleFullscreen} title="Full screen"><Icon name="fullscreen" size={18} /></button>
      </div>
    {/if}
  {/if}
</div>

<style>
  .player { position: absolute; inset: 60px 0 0 0; background: #000; }
  .player:fullscreen { inset: 0; }
  video { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: contain; background: #000; }

  .bar {
    position: absolute; left: 0; right: 0; bottom: 0;
    display: flex; align-items: center; gap: 10px;
    padding: 18px 14px 10px;
    background: linear-gradient(transparent, rgba(0, 0, 0, 0.75));
    opacity: 0; transition: opacity 0.2s;
  }
  .player:hover .bar, .bar:focus-within, .player.paused .bar { opacity: 1; }
  .ctl { background: transparent; border: 0; color: #eee; padding: 6px; border-radius: 50%; display: flex; }
  .ctl:hover { background: rgba(255, 255, 255, 0.15); }
  .time { font-size: 12px; color: #ddd; font-variant-numeric: tabular-nums; white-space: nowrap; }
  .seek { flex: 1; min-width: 80px; accent-color: var(--accent); }
  .vol { width: 80px; accent-color: var(--accent); }
  .badge {
    font-size: 11px; color: #ccc; border: 1px solid rgba(255, 255, 255, 0.3);
    border-radius: 10px; padding: 1px 8px; white-space: nowrap;
  }

  .spinner {
    position: absolute; left: 50%; top: 50%; transform: translate(-50%, -50%);
    display: flex; align-items: center; gap: 10px;
    background: rgba(0, 0, 0, 0.6); color: #eee; font-size: 13px;
    padding: 10px 16px; border-radius: 20px; pointer-events: none;
  }
  .spinner span {
    width: 14px; height: 14px; border-radius: 50%;
    border: 2px solid rgba(255, 255, 255, 0.3); border-top-color: #fff;
    animation: spin 0.8s linear infinite;
  }
  @keyframes spin { to { transform: rotate(360deg); } }

  .fallback { position: absolute; inset: 0; display: flex; align-items: center; justify-content: center; }
  .fallback img { max-width: 100%; max-height: 100%; opacity: 0.35; }
  .msg { position: absolute; text-align: center; }
  .hint { color: #aaa; font-size: 13px; margin-top: -6px; }
</style>
