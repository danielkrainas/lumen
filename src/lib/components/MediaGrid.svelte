<script lang="ts">
  // Virtualized, date-grouped media grid. Only the layout (group sizes) is
  // loaded up front; items are fetched in pages as they scroll into view, and
  // only tiles near the viewport exist in the DOM. Handles 50k+ items.
  import { untrack } from "svelte";
  import { api, formatGroupKey, type Filter, type Group, type GroupBy, type Item } from "../api";
  import { app, selection, errorToast, DRAG_MIME } from "../store.svelte";
  import Tile from "./Tile.svelte";
  import Icon from "./Icon.svelte";

  let {
    filter,
    groupBy,
    emptyTitle = "Nothing here yet",
    emptyText = "",
  }: { filter: Filter; groupBy: GroupBy; emptyTitle?: string; emptyText?: string } = $props();

  const PAGE = 240;
  const PAD = 20;
  const GAP = 4;
  const GROUP_GAP = 16;

  let scroller: HTMLDivElement | undefined = $state();
  let width = $state(0);
  let height = $state(0);
  let scrollTop = $state(0);
  let groups = $state<Group[]>([]);
  let loaded = $state(false);

  // Page cache is deliberately non-reactive; `cacheVersion` signals updates.
  let pages = new Map<number, Item[]>();
  let fresh = new Set<number>();
  let inflight = new Set<number>();
  let generation = 0;
  let cacheVersion = $state(0);
  let lastClicked = -1;
  let prevKey = "";

  const filterKey = $derived(JSON.stringify(filter) + "|" + groupBy);
  const header = $derived(groupBy === "none" ? 0 : 48);

  // (Re)load group sizes when the filter changes or the library changes on disk.
  $effect(() => {
    const key = filterKey;
    const f = $state.snapshot(filter) as Filter;
    const g = groupBy;
    void app.libraryVersion;
    const myGen = ++generation;
    const filterChanged = key !== prevKey;
    prevKey = key;
    if (filterChanged) {
      pages = new Map();
      lastClicked = -1;
      untrack(() => { if (scroller) scroller.scrollTop = 0; });
      scrollTop = 0;
    }
    fresh = new Set(); // keep stale pages on screen until replacements arrive
    inflight = new Set();
    api.groups(f, g)
      .then((gs) => {
        if (myGen !== generation) return;
        groups = gs;
        loaded = true;
        cacheVersion++;
      })
      .catch(errorToast);
  });

  const cols = $derived(Math.max(1, Math.floor((width - PAD * 2 + GAP) / (app.tileSize + GAP))));
  const tile = $derived(width > 0 ? (width - PAD * 2 - GAP * (cols - 1)) / cols : app.tileSize);

  interface Section { key: string; count: number; start: number; top: number; rows: number; bottom: number }

  const layout = $derived.by(() => {
    let top = 8;
    let start = 0;
    const sections: Section[] = [];
    for (const g of groups) {
      const rows = Math.ceil(g.count / cols);
      const h = header + rows * (tile + GAP);
      sections.push({ key: g.key, count: g.count, start, top, rows, bottom: top + h });
      top += h + GROUP_GAP;
      start += g.count;
    }
    return { sections, total: start, height: top + 48 };
  });

  function itemAt(i: number): Item | undefined {
    return pages.get(Math.floor(i / PAGE))?.[i % PAGE];
  }

  interface TilePos { index: number; x: number; y: number; item: Item | undefined }

  const visible = $derived.by(() => {
    void cacheVersion;
    const y0 = scrollTop - height;
    const y1 = scrollTop + height * 2;
    const secs = layout.sections;
    const headers: Section[] = [];
    const tiles: TilePos[] = [];
    // Binary search the first section that ends below y0.
    let lo = 0, hi = secs.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (secs[mid].bottom < y0) lo = mid + 1; else hi = mid;
    }
    const step = tile + GAP;
    for (let s = lo; s < secs.length && secs[s].top <= y1; s++) {
      const sec = secs[s];
      if (header) headers.push(sec);
      const body = sec.top + header;
      const r0 = Math.max(0, Math.floor((y0 - body) / step));
      const r1 = Math.min(sec.rows - 1, Math.floor((y1 - body) / step));
      for (let r = r0; r <= r1; r++) {
        for (let c = 0; c < cols; c++) {
          const idx = r * cols + c;
          if (idx >= sec.count) break;
          const index = sec.start + idx;
          tiles.push({ index, x: PAD + c * step, y: body + r * step, item: itemAt(index) });
        }
      }
    }
    return { headers, tiles };
  });

  // Fetch any page touched by the visible window.
  $effect(() => {
    const tiles = visible.tiles;
    if (!tiles.length) return;
    const first = Math.floor(tiles[0].index / PAGE);
    const last = Math.floor(tiles[tiles.length - 1].index / PAGE);
    for (let p = first; p <= last; p++) loadPage(p);
  });

  function loadPage(p: number) {
    if (fresh.has(p) || inflight.has(p)) return;
    inflight.add(p);
    const myGen = generation;
    api.items($state.snapshot(filter) as Filter, p * PAGE, PAGE)
      .then((items) => {
        if (myGen !== generation) return;
        pages.set(p, items);
        fresh.add(p);
        inflight.delete(p);
        cacheVersion++;
      })
      .catch((e) => { inflight.delete(p); errorToast(e); });
  }

  let raf = 0;
  function onScroll() {
    if (raf) return;
    raf = requestAnimationFrame(() => {
      raf = 0;
      if (scroller) scrollTop = scroller.scrollTop;
    });
  }

  // --- selection & opening --------------------------------------------------

  async function idsInRange(from: number, count: number): Promise<number[]> {
    return api.ids($state.snapshot(filter) as Filter, from, count);
  }

  async function clickTile(e: MouseEvent, t: TilePos) {
    if (!t.item) return;
    if (e.shiftKey && lastClicked >= 0) {
      const a = Math.min(lastClicked, t.index), b = Math.max(lastClicked, t.index);
      try { for (const id of await idsInRange(a, b - a + 1)) selection.add(id); } catch (err) { errorToast(err); }
    } else if (e.ctrlKey || e.metaKey || selection.size > 0) {
      toggle(t.item.id);
    } else {
      app.viewer = { filter: $state.snapshot(filter) as Filter, index: t.index, total: layout.total };
    }
    lastClicked = t.index;
  }

  function toggle(id: number) {
    if (selection.has(id)) selection.delete(id); else selection.add(id);
  }

  function groupSelectedState(sec: Section): boolean {
    void cacheVersion;
    if (selection.size === 0) return false;
    for (let i = sec.start; i < sec.start + sec.count; i++) {
      const it = itemAt(i);
      if (!it || !selection.has(it.id)) return false;
    }
    return true;
  }

  async function toggleGroup(sec: Section) {
    try {
      const ids = await idsInRange(sec.start, sec.count);
      const all = ids.every((id) => selection.has(id));
      for (const id of ids) all ? selection.delete(id) : selection.add(id);
    } catch (e) { errorToast(e); }
  }

  function dragStart(e: DragEvent, t: TilePos) {
    if (!t.item || !e.dataTransfer) return;
    const ids = selection.has(t.item.id) ? [...selection] : [t.item.id];
    e.dataTransfer.setData(DRAG_MIME, JSON.stringify(ids));
    e.dataTransfer.setData("text/plain", `${ids.length} item(s)`);
    e.dataTransfer.effectAllowed = "copy";
  }

  async function onKey(e: KeyboardEvent) {
    if (app.viewer || app.dialog) return;
    const target = e.target;
    if (target instanceof HTMLElement && target.closest("input, textarea, select")) return;
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "a") {
      e.preventDefault();
      try { for (const id of await idsInRange(0, layout.total)) selection.add(id); } catch (err) { errorToast(err); }
    } else if (e.key === "Escape" && selection.size) {
      selection.clear();
    } else if (e.key === "PageDown" || e.key === "PageUp" || e.key === "Home" || e.key === "End") {
      if (!scroller) return;
      e.preventDefault();
      const d = { PageDown: height * 0.9, PageUp: -height * 0.9, Home: -1e12, End: 1e12 }[e.key] ?? 0;
      scroller.scrollBy({ top: d });
    }
  }

  // --- date scrubber (year markers) -----------------------------------------

  const markers = $derived.by(() => {
    if (groupBy === "none" || layout.height <= height * 1.5) return [];
    const out: { label: string; top: number; y: number }[] = [];
    let lastYear = "";
    let lastY = -100;
    const track = height - 24;
    for (const s of layout.sections) {
      const year = s.key.slice(0, 4);
      if (year === lastYear) continue;
      lastYear = year;
      const y = 12 + (s.top / layout.height) * track;
      if (y - lastY < 18) continue;
      lastY = y;
      out.push({ label: year, top: s.top, y });
    }
    return out;
  });

  const scrubLabel = $derived.by(() => {
    const secs = layout.sections;
    let lo = 0, hi = secs.length - 1;
    if (hi < 0) return "";
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (secs[mid].top <= scrollTop + 60) lo = mid; else hi = mid - 1;
    }
    return formatGroupKey(secs[lo].key, groupBy === "day" ? "month" : groupBy);
  });

  let scrubbing = $state(false);
  function scrubTo(e: PointerEvent) {
    if (!scroller) return;
    const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const frac = Math.min(1, Math.max(0, (e.clientY - rect.top - 12) / (rect.height - 24)));
    scroller.scrollTop = frac * (layout.height - height);
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="grid-wrap">
  <div class="scroller" bind:this={scroller} bind:clientWidth={width} bind:clientHeight={height} onscroll={onScroll}>
    {#if loaded && layout.total === 0}
      <div class="empty">
        <Icon name="image" size={48} />
        <h2>{emptyTitle}</h2>
        {#if emptyText}<p>{emptyText}</p>{/if}
      </div>
    {/if}
    <div class="canvas" style:height="{layout.height}px">
      {#each visible.headers as sec (sec.key)}
        {@const allSel = groupSelectedState(sec)}
        <div class="group-header" style:top="{sec.top}px" style:left="{PAD}px" style:height="{header}px">
          <button class="gcheck" class:on={allSel} class:show={selection.size > 0} onclick={() => toggleGroup(sec)} aria-label="Select group">
            <Icon name="check" size={12} />
          </button>
          <span class="glabel">{formatGroupKey(sec.key, groupBy)}</span>
          <span class="gcount">{sec.count}</span>
        </div>
      {/each}
      {#each visible.tiles as t (t.index)}
        <div class="slot" style:transform="translate({t.x}px, {t.y}px)">
          <Tile
            item={t.item}
            size={tile}
            selected={!!t.item && selection.has(t.item.id)}
            selecting={selection.size > 0}
            onclick={(e) => clickTile(e, t)}
            ontoggle={() => { if (t.item) { toggle(t.item.id); lastClicked = t.index; } }}
            ondragstart={(e) => dragStart(e, t)}
          />
        </div>
      {/each}
    </div>
  </div>

  {#if markers.length > 1}
    <div
      class="scrubber"
      class:active={scrubbing}
      role="scrollbar"
      aria-controls="grid"
      aria-valuenow={scrollTop}
      tabindex="-1"
      onpointerdown={(e) => { scrubbing = true; (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId); scrubTo(e); }}
      onpointermove={(e) => { if (scrubbing) scrubTo(e); }}
      onpointerup={() => (scrubbing = false)}
    >
      {#each markers as m (m.label)}
        <span class="year" style:top="{m.y}px">{m.label}</span>
      {/each}
      <div class="thumb" style:top="{12 + (scrollTop / Math.max(1, layout.height)) * (height - 24)}px">
        <span class="bubble">{scrubLabel}</span>
      </div>
    </div>
  {/if}
</div>

<style>
  .grid-wrap { position: relative; flex: 1; min-height: 0; display: flex; }
  .scroller {
    flex: 1;
    overflow-y: auto;
    overflow-x: hidden;
    position: relative;
    outline: none;
  }
  .canvas { position: relative; width: 100%; }
  .slot { position: absolute; top: 0; left: 0; will-change: transform; }
  .group-header {
    position: absolute;
    display: flex; align-items: center; gap: 10px;
    font-size: 14px; font-weight: 600;
    color: var(--text);
  }
  .gcount { color: var(--muted); font-weight: 400; font-size: 12px; }
  .gcheck {
    width: 20px; height: 20px; border-radius: 50%;
    border: 2px solid var(--muted);
    background: transparent; color: transparent;
    display: none; align-items: center; justify-content: center; padding: 0;
  }
  .group-header:hover .gcheck, .gcheck.show { display: flex; }
  .gcheck.on { background: var(--accent); border-color: var(--accent); color: white; }
  .empty {
    position: absolute; inset: 0;
    display: flex; flex-direction: column; align-items: center; justify-content: center;
    color: var(--muted); gap: 8px; text-align: center; padding: 40px;
  }
  .empty h2 { margin: 8px 0 0; color: var(--text); font-weight: 500; font-size: 18px; }
  .empty p { margin: 0; max-width: 420px; line-height: 1.5; }

  .scrubber {
    position: absolute; right: 12px; top: 0; bottom: 0; width: 56px;
    cursor: ns-resize;
    user-select: none;
  }
  .year {
    position: absolute; right: 14px;
    transform: translateY(-50%);
    font-size: 11px; color: var(--muted);
    opacity: 0; transition: opacity 0.15s;
  }
  .scrubber:hover .year, .scrubber.active .year { opacity: 1; }
  .scrubber:hover, .scrubber.active { background: linear-gradient(to left, rgba(15, 17, 21, 0.9) 40%, transparent); }
  .thumb {
    position: absolute; right: 4px; width: 22px; height: 3px;
    background: var(--accent); border-radius: 2px;
    transform: translateY(-50%);
    opacity: 0.0; transition: opacity 0.15s;
  }
  .scrubber:hover .thumb, .scrubber.active .thumb { opacity: 1; }
  .bubble {
    position: absolute; right: 30px; top: 50%; transform: translateY(-50%);
    white-space: nowrap;
    background: var(--panel-2); color: var(--text);
    padding: 4px 10px; border-radius: 12px; font-size: 12px;
    box-shadow: 0 2px 10px rgba(0,0,0,0.4);
  }
</style>
