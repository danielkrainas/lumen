// Global UI state (Svelte 5 runes).
import { SvelteSet } from "svelte/reactivity";
import {
  api, dayEnd, dayStart, setMediaBase,
  type AlbumInfo, type Filter, type GroupBy, type ImportStatus, type Overview, type ScanStatus, type TagInfo,
} from "./api";

export type View =
  | { kind: "photos" }
  | { kind: "favorites" }
  | { kind: "videos" }
  | { kind: "albums" }
  | { kind: "album"; id: number }
  | { kind: "folders"; dir: string | null; recursive: boolean }
  | { kind: "places" }
  | { kind: "place"; lat: number; lon: number }
  | { kind: "duplicates" }
  | { kind: "settings" };

export type Dialog =
  | { kind: "import"; sources?: string[] }
  | { kind: "tags"; ids: number[] }
  | { kind: "album-picker"; ids: number[] }
  | { kind: "prompt"; title: string; label: string; value: string; confirm: string; resolve: (v: string | null) => void }
  | { kind: "confirm"; title: string; message: string; confirm: string; danger?: boolean; resolve: (ok: boolean) => void };

export interface Toast { id: number; text: string; kind: "info" | "error" }

export interface ViewerState {
  filter: Filter;
  index: number;
  total: number;
}

export const app = $state({
  view: { kind: "photos" } as View,
  overview: null as Overview | null,
  albums: [] as AlbumInfo[],
  tags: [] as TagInfo[],
  search: { query: "", kind: "all" as "all" | "photo" | "video", from: "", to: "", tags: [] as number[] },
  groupBy: (localStorage.getItem("lumen.groupBy") as GroupBy) || "day",
  tileSize: Number(localStorage.getItem("lumen.tileSize")) || 190,
  /** Bumped when the library changes on disk; grids reload but keep scroll. */
  libraryVersion: 0,
  /** Bumped while thumbnails are generated so failed tiles retry. */
  thumbEpoch: 0,
  scan: null as ScanStatus | null,
  import: null as ImportStatus | null,
  thumbsPending: 0,
  viewer: null as ViewerState | null,
  dialog: null as Dialog | null,
  toasts: [] as Toast[],
});

export const selection = new SvelteSet<number>();

$effect.root(() => {
  $effect(() => localStorage.setItem("lumen.groupBy", app.groupBy));
  $effect(() => localStorage.setItem("lumen.tileSize", String(app.tileSize)));
});

/** Filter for the current view, combined with the search bar. */
export function currentFilter(): Filter {
  const s = app.search;
  const f: Filter = {
    query: s.query.trim() || null,
    kind: s.kind === "all" ? null : s.kind,
    date_from: dayStart(s.from),
    date_to: dayEnd(s.to),
    tags: [...s.tags],
  };
  const v = app.view;
  switch (v.kind) {
    case "favorites": f.favorites = true; break;
    case "videos": f.kind = "video"; break;
    case "album": f.album_id = v.id; break;
    case "folders": if (v.dir) { f.dir = v.dir; f.recursive = v.recursive; } break;
    case "place": f.geo = [v.lat - 0.05, v.lat + 0.05, v.lon - 0.05, v.lon + 0.05]; break;
  }
  return f;
}

export function setView(v: View) {
  selection.clear();
  app.view = v;
}

let toastId = 0;
export function toast(text: string, kind: "info" | "error" = "info") {
  const id = ++toastId;
  app.toasts.push({ id, text, kind });
  setTimeout(() => { app.toasts = app.toasts.filter((t) => t.id !== id); }, kind === "error" ? 7000 : 3500);
}

export function errorToast(e: unknown) {
  toast(typeof e === "string" ? e : (e as Error)?.message ?? String(e), "error");
}

export async function refreshOverview() {
  try {
    const o = await api.overview();
    app.overview = o;
    setMediaBase(o.media_base_url);
    app.thumbsPending = o.thumbs_pending;
    if (!app.scan || !app.scan.running) app.scan = o.scan;
    if (!app.import || !app.import.running) app.import = o.import;
  } catch (e) { errorToast(e); }
}

export async function refreshAlbums() {
  try { app.albums = await api.albums(); } catch (e) { errorToast(e); }
}

export async function refreshTags() {
  try { app.tags = await api.tags(); } catch (e) { errorToast(e); }
}

export function prompt(title: string, label: string, value = "", confirm = "OK"): Promise<string | null> {
  return new Promise((resolve) => { app.dialog = { kind: "prompt", title, label, value, confirm, resolve }; });
}

export function confirmDialog(title: string, message: string, confirm = "OK", danger = false): Promise<boolean> {
  return new Promise((resolve) => { app.dialog = { kind: "confirm", title, message, confirm, danger, resolve }; });
}

/** Ids carried by a drag from the grid. */
export const DRAG_MIME = "application/x-lumen-ids";
