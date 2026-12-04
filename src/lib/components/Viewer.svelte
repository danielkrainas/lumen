<script lang="ts">
  import {
    api, thumbUrl, originalUrl, videoUrl, formatTaken, formatBytes, formatDuration, nf,
    type Detail, type Item,
  } from "../api";
  import { app, errorToast, refreshTags, refreshOverview } from "../store.svelte";
  import Icon from "./Icon.svelte";

  const v = $derived(app.viewer!);
  let index = $state(app.viewer!.index);
  let total = $state(app.viewer!.total);
  let item = $state<Item | null>(null);
  let detail = $state<Detail | null>(null);
  let showInfo = $state(localStorage.getItem("lumen.info") === "1");
  let hiRes = $state(false);
  let videoError = $state(false);
  let tagInput = $state("");
  let changed = false;

  // --- item loading (small window cache around the current index) ---------
  const cache = new Map<number, Item>();
  async function itemAt(i: number): Promise<Item | undefined> {
    if (cache.has(i)) return cache.get(i);
    const from = Math.max(0, i - 25);
    const items = await api.items(v.filter, from, 51);
    items.forEach((it, k) => cache.set(from + k, it));
    return cache.get(i);
  }

  $effect(() => {
    const i = index;
    let cancelled = false;
    itemAt(i).then(async (it) => {
      if (cancelled || !it) return;
      item = it;
      resetZoom();
      hiRes = false;
      videoError = false;
      detail = await api.media(it.id);
      if (cancelled) return;
      // Swap in the full-resolution original for formats the webview can draw.
      if (detail.media_type === 0 && detail.displayable && detail.exists) {
        const img = new Image();
        img.onload = () => { if (!cancelled && item?.id === it.id) hiRes = true; };
        img.src = originalUrl(it.id, it.mtime);
      }
      // Warm neighbours.
      for (const n of [i + 1, i - 1]) {
        if (n >= 0 && n < total) itemAt(n).then((x) => { if (x) new Image().src = thumbUrl(x.id, "l", x.mtime); });
      }
    }).catch(errorToast);
    return () => { cancelled = true; };
  });

  $effect(() => localStorage.setItem("lumen.info", showInfo ? "1" : "0"));

  function go(delta: number) {
    const n = index + delta;
    if (n >= 0 && n < total) index = n;
  }

  function close() {
    app.viewer = null;
    if (changed) app.libraryVersion++;
  }

  // --- zoom & pan ------------------------------------------------------------
  let scale = $state(1);
  let tx = $state(0);
  let ty = $state(0);
  let stage: HTMLDivElement | undefined = $state();
  let dragging: { x: number; y: number; tx: number; ty: number } | null = null;

  function resetZoom() { scale = 1; tx = 0; ty = 0; }

  function zoomAt(mx: number, my: number, next: number) {
    next = Math.min(10, Math.max(1, next));
    if (next === 1) return resetZoom();
    tx = mx - (mx - tx) * (next / scale);
    ty = my - (my - ty) * (next / scale);
    scale = next;
  }

  function stagePoint(e: { clientX: number; clientY: number }) {
    const r = stage!.getBoundingClientRect();
    return [e.clientX - r.left, e.clientY - r.top] as const;
  }

  function onWheel(e: WheelEvent) {
    if (item?.media_type === 1) return;
    e.preventDefault();
    const [x, y] = stagePoint(e);
    zoomAt(x, y, scale * Math.exp(-e.deltaY * 0.0025));
  }

  function onDblClick(e: MouseEvent) {
    if (item?.media_type === 1) return;
    const [x, y] = stagePoint(e);
    if (scale > 1) resetZoom(); else zoomAt(x, y, 2.5);
  }

  function onPointerDown(e: PointerEvent) {
    if (scale <= 1 || e.button !== 0) return;
    dragging = { x: e.clientX, y: e.clientY, tx, ty };
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  }
  function onPointerMove(e: PointerEvent) {
    if (!dragging) return;
    tx = dragging.tx + e.clientX - dragging.x;
    ty = dragging.ty + e.clientY - dragging.y;
  }
  function onPointerUp() { dragging = null; }

  function keyZoom(factor: number) {
    if (!stage) return;
    zoomAt(stage.clientWidth / 2, stage.clientHeight / 2, scale * factor);
  }

  // --- actions -----------------------------------------------------------------
  async function toggleFavorite() {
    if (!detail) return;
    try {
      await api.setFavorite([detail.id], !detail.favorite);
      detail.favorite = !detail.favorite;
      if (item) item.favorite = detail.favorite;
      changed = true;
      refreshOverview();
    } catch (e) { errorToast(e); }
  }

  async function addTag() {
    const names = tagInput.split(",").map((s) => s.trim()).filter(Boolean);
    if (!detail || !names.length) return;
    try {
      await api.addTags([detail.id], names);
      tagInput = "";
      detail = await api.media(detail.id);
      refreshTags();
    } catch (e) { errorToast(e); }
  }

  async function removeTag(tagId: number) {
    if (!detail) return;
    try {
      await api.removeTags([detail.id], [tagId]);
      detail = await api.media(detail.id);
      refreshTags();
    } catch (e) { errorToast(e); }
  }

  function onKey(e: KeyboardEvent) {
    const target = e.target;
    if (target instanceof HTMLElement && target.closest("input, textarea")) {
      if (e.key === "Escape") target.blur();
      return;
    }
    switch (e.key) {
      case "ArrowRight": go(1); break;
      case "ArrowLeft": go(-1); break;
      case "Escape": if (scale > 1) resetZoom(); else close(); break;
      case "i": showInfo = !showInfo; break;
      case "f": toggleFavorite(); break;
      case "+": case "=": keyZoom(1.5); break;
      case "-": keyZoom(1 / 1.5); break;
      case "0": resetZoom(); break;
      default: return;
    }
    e.preventDefault();
  }

  const dims = $derived(detail?.width && detail?.height ? `${detail.width} × ${detail.height}` : "");
  const mp = $derived(detail?.width && detail?.height ? (detail.width * detail.height) / 1e6 : 0);
  const dateSourceLabel: Record<string, string> = {
    exif: "from EXIF", video: "from video metadata", filename: "from filename", mtime: "from file modified time",
  };
</script>

<svelte:window onkeydown={onKey} />

<div class="viewer" role="dialog" aria-modal="true" aria-label="Viewer">
  <div class="main">
    <header>
      <button class="icon" onclick={close} title="Back (Esc)"><Icon name="left" size={22} /></button>
      <div class="title">
        <div class="name">{item?.filename ?? ""}</div>
        {#if item}<div class="sub">{formatTaken(item.taken_at)} · {nf.format(index + 1)} / {nf.format(total)}</div>{/if}
      </div>
      <div class="spacer"></div>
      {#if item?.media_type === 0}
        <button class="icon" onclick={() => keyZoom(1 / 1.5)} title="Zoom out (-)"><Icon name="zoomout" /></button>
        <span class="zoom">{Math.round(scale * 100)}%</span>
        <button class="icon" onclick={() => keyZoom(1.5)} title="Zoom in (+)"><Icon name="zoomin" /></button>
      {/if}
      <button class="icon" class:fav={detail?.favorite} onclick={toggleFavorite} title="Favorite (F)">
        <Icon name="heart" fill={detail?.favorite} />
      </button>
      <button class="icon" onclick={() => detail && api.openExternal(detail.id).catch(errorToast)} title="Open in default app">
        <Icon name="external" />
      </button>
      <button class="icon" class:on={showInfo} onclick={() => (showInfo = !showInfo)} title="Info (I)"><Icon name="info" /></button>
    </header>

    <div
      class="stage"
      bind:this={stage}
      onwheel={onWheel}
      ondblclick={onDblClick}
      onpointerdown={onPointerDown}
      onpointermove={onPointerMove}
      onpointerup={onPointerUp}
      class:grab={scale > 1}
      role="presentation"
    >
      {#if item}
        {#if item.media_type === 1}
          {#key item.id}
            {#if !videoError}
              <!-- svelte-ignore a11y_media_has_caption -->
              <video
                src={videoUrl(item.id, item.mtime)}
                poster={thumbUrl(item.id, "l", item.mtime)}
                controls
                autoplay
                onerror={() => (videoError = true)}
              ></video>
            {:else}
              <div class="video-fallback">
                <img src={thumbUrl(item.id, "l", item.mtime)} alt="" />
                <div class="msg">
                  <p>This video format can't be played inside Lumen.</p>
                  <button class="btn primary" onclick={() => item && api.openExternal(item.id).catch(errorToast)}>
                    <Icon name="external" size={16} /> Open in system player
                  </button>
                </div>
              </div>
            {/if}
          {/key}
        {:else}
          <div class="layer" style:transform="translate({tx}px, {ty}px) scale({scale})">
            {#key item.id}
              <img
                src={hiRes ? originalUrl(item.id, item.mtime) : thumbUrl(item.id, "l", item.mtime)}
                alt={item.filename}
                draggable="false"
              />
            {/key}
          </div>
        {/if}
      {/if}

      {#if index > 0}
        <button class="nav prev" onclick={() => go(-1)} title="Previous (←)"><Icon name="left" size={28} /></button>
      {/if}
      {#if index < total - 1}
        <button class="nav next" onclick={() => go(1)} title="Next (→)"><Icon name="right" size={28} /></button>
      {/if}
    </div>
  </div>

  {#if showInfo && detail}
    <aside class="info">
      <h3>Info</h3>
      <dl>
        <dt><Icon name="calendar" size={16} /></dt>
        <dd>
          <div>{formatTaken(detail.taken_at, { dateStyle: "full", timeStyle: "medium" })}</div>
          <div class="muted">{dateSourceLabel[detail.date_source] ?? detail.date_source}</div>
        </dd>

        <dt><Icon name={detail.media_type === 1 ? "film" : "image"} size={16} /></dt>
        <dd>
          <div class="break">{detail.filename}</div>
          <div class="muted">
            {[mp ? `${mp.toFixed(1)} MP` : "", dims, formatBytes(detail.size), detail.duration ? formatDuration(detail.duration) : ""].filter(Boolean).join(" · ")}
          </div>
        </dd>

        {#if detail.camera_make || detail.camera_model}
          <dt><Icon name="info" size={16} /></dt>
          <dd>
            <div>{[detail.camera_make, detail.camera_model].filter(Boolean).join(" ")}</div>
            {#if detail.meta}
              <div class="muted">
                {[detail.meta["Aperture"], detail.meta["Exposure"], detail.meta["Focal length"], detail.meta["ISO"] ? `ISO ${detail.meta["ISO"]}` : ""].filter(Boolean).join(" · ")}
              </div>
            {/if}
          </dd>
        {/if}

        {#if detail.lat != null && detail.lon != null}
          <dt><Icon name="pin" size={16} /></dt>
          <dd>
            <div>{detail.lat.toFixed(5)}, {detail.lon.toFixed(5)}</div>
            <button class="link" onclick={() => { const d = detail!; close(); app.view = { kind: "place", lat: Math.round(d.lat! * 10) / 10, lon: Math.round(d.lon! * 10) / 10 }; }}>
              Show photos taken nearby
            </button>
          </dd>
        {/if}

        <dt><Icon name="folder" size={16} /></dt>
        <dd>
          <div class="break muted">{detail.dir}</div>
          {#if !detail.exists}<div class="warn">File is missing on disk</div>{/if}
          <button class="link" onclick={() => detail && api.reveal(detail.id).catch(errorToast)}>Show in file manager</button>
        </dd>
      </dl>

      <h4>Tags</h4>
      <div class="chips">
        {#each detail.tags as t (t.id)}
          <span class="chip">{t.name}<button onclick={() => removeTag(t.id)} aria-label="Remove tag"><Icon name="x" size={12} /></button></span>
        {/each}
      </div>
      <form onsubmit={(e) => { e.preventDefault(); addTag(); }}>
        <input placeholder="Add tags (comma separated)" bind:value={tagInput} list="viewer-tags" />
        <datalist id="viewer-tags">
          {#each app.tags as t (t.id)}<option value={t.name}></option>{/each}
        </datalist>
      </form>

      {#if detail.albums.length}
        <h4>Albums</h4>
        <div class="chips">
          {#each detail.albums as a (a.id)}
            <button class="chip link-chip" onclick={() => { close(); app.view = { kind: "album", id: a.id }; }}>{a.name}</button>
          {/each}
        </div>
      {/if}

      {#if detail.meta && Object.keys(detail.meta).length}
        <h4>Details</h4>
        <table>
          <tbody>
            {#each Object.entries(detail.meta) as [k, val] (k)}
              <tr><th>{k}</th><td>{val}</td></tr>
            {/each}
          </tbody>
        </table>
      {/if}
    </aside>
  {/if}
</div>

<style>
  .viewer {
    position: fixed; inset: 0; z-index: 50;
    background: #000;
    display: flex;
    color: #eee;
  }
  .main { flex: 1; display: flex; flex-direction: column; min-width: 0; position: relative; }
  header {
    position: absolute; top: 0; left: 0; right: 0; z-index: 2;
    display: flex; align-items: center; gap: 6px;
    padding: 10px 12px;
    background: linear-gradient(rgba(0,0,0,0.7), transparent);
  }
  .title { min-width: 0; }
  .name { font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .sub { font-size: 12px; color: #aaa; }
  .spacer { flex: 1; }
  .zoom { font-size: 12px; color: #aaa; min-width: 40px; text-align: center; }
  .icon { background: transparent; color: #eee; border: 0; padding: 8px; border-radius: 50%; display: flex; }
  .icon:hover { background: rgba(255,255,255,0.12); }
  .icon.fav { color: var(--fav); }
  .icon.on { background: rgba(255,255,255,0.16); }

  .stage { flex: 1; position: relative; overflow: hidden; touch-action: none; }
  .stage.grab { cursor: grab; }
  .layer { position: absolute; inset: 0; transform-origin: 0 0; display: flex; align-items: center; justify-content: center; }
  /* Originals are shown as-is; the browser applies their EXIF orientation (thumbnails are pre-rotated). */
  .layer img, video { max-width: 100%; max-height: 100%; object-fit: contain; user-select: none; image-orientation: from-image; }
  video { position: absolute; inset: 60px 0 0 0; margin: auto; width: 100%; height: calc(100% - 60px); background: #000; }
  .video-fallback { position: absolute; inset: 0; display: flex; align-items: center; justify-content: center; }
  .video-fallback img { max-width: 100%; max-height: 100%; opacity: 0.35; }
  .video-fallback .msg { position: absolute; text-align: center; }

  .nav {
    position: absolute; top: 50%; transform: translateY(-50%);
    background: rgba(0,0,0,0.35); color: white; border: 0;
    width: 48px; height: 48px; border-radius: 50%;
    display: flex; align-items: center; justify-content: center;
    opacity: 0; transition: opacity 0.15s;
  }
  .stage:hover .nav { opacity: 1; }
  .nav:hover { background: rgba(255,255,255,0.18); }
  .prev { left: 16px; }
  .next { right: 16px; }

  .info {
    width: 340px; flex-shrink: 0;
    background: var(--panel);
    color: var(--text);
    overflow-y: auto;
    padding: 18px 20px;
    border-left: 1px solid var(--border);
  }
  .info h3 { margin: 4px 0 16px; font-size: 16px; font-weight: 600; }
  .info h4 { margin: 20px 0 8px; font-size: 12px; text-transform: uppercase; letter-spacing: 0.06em; color: var(--muted); }
  dl { display: grid; grid-template-columns: 24px 1fr; gap: 14px 10px; margin: 0; }
  dt { color: var(--muted); padding-top: 2px; }
  dd { margin: 0; font-size: 13px; line-height: 1.5; min-width: 0; }
  .muted { color: var(--muted); font-size: 12px; }
  .warn { color: var(--danger); font-size: 12px; }
  .break { word-break: break-all; }
  .link { background: none; border: 0; color: var(--accent); padding: 0; font-size: 12px; cursor: pointer; }
  .chips { display: flex; flex-wrap: wrap; gap: 6px; margin-bottom: 8px; }
  .chip {
    display: inline-flex; align-items: center; gap: 4px;
    background: var(--panel-2); border: 1px solid var(--border);
    border-radius: 14px; padding: 3px 6px 3px 10px; font-size: 12px; color: var(--text);
  }
  .chip button { background: none; border: 0; color: var(--muted); padding: 2px; display: flex; }
  .link-chip { padding: 3px 10px; cursor: pointer; }
  .info input { width: 100%; }
  table { width: 100%; font-size: 12px; border-collapse: collapse; }
  th { text-align: left; color: var(--muted); font-weight: 400; padding: 3px 8px 3px 0; vertical-align: top; white-space: nowrap; }
  td { padding: 3px 0; word-break: break-word; }
</style>
