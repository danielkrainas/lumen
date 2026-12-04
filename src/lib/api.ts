// Typed wrappers around the Rust commands. The frontend never touches the
// filesystem or database directly.
import { invoke } from "@tauri-apps/api/core";

export interface Filter {
  kind?: "photo" | "video" | null;
  query?: string | null;
  date_from?: number | null;
  date_to?: number | null;
  tags?: number[];
  favorites?: boolean;
  album_id?: number | null;
  root_id?: number | null;
  dir?: string | null;
  recursive?: boolean;
  geo?: [number, number, number, number] | null;
  duplicates?: boolean;
}

export type GroupBy = "day" | "month" | "year" | "none";

export interface Group { key: string; count: number }

export interface Item {
  id: number;
  media_type: number; // 0 photo, 1 video
  taken_at: number;
  mtime: number;
  duration: number | null;
  favorite: boolean;
  width: number | null;
  height: number | null;
  thumb_state: number; // 0 pending, 1 ready, 2 failed
  filename: string;
}

export interface NamedId { id: number; name: string }

export interface Detail {
  id: number; path: string; dir: string; filename: string; ext: string;
  media_type: number; size: number; mtime: number; taken_at: number; date_source: string;
  width: number | null; height: number | null; orientation: number; duration: number | null;
  lat: number | null; lon: number | null; camera_make: string | null; camera_model: string | null;
  meta: Record<string, string> | null; hash: string | null; favorite: boolean; thumb_state: number;
  displayable: boolean; exists: boolean; tags: NamedId[]; albums: NamedId[];
}

export interface RootInfo { id: number; path: string; count: number; available: boolean }

export interface Config {
  db_path: string | null;
  cache_dir: string | null;
  import_template: string;
  import_target_root: number | null;
  import_skip_duplicates: boolean;
  watch_folders: boolean;
}

export interface ScanStatus {
  running: boolean; phase: string; root: string; done: number; total: number;
  added: number; updated: number; removed: number; message: string | null;
}

export interface ImportStatus {
  running: boolean; total: number; done: number; copied: number; duplicates: number;
  failed: number; current: string; errors: string[]; cancelled: boolean;
}

export interface Overview {
  roots: RootInfo[];
  total: number; photos: number; videos: number; favorites: number; with_location: number;
  thumbs_pending: number;
  tools: { ffmpeg: string | null; ffprobe: string | null };
  paths: { config_file: string; db_path: string; cache_dir: string };
  config: Config;
  scan: ScanStatus;
  import: ImportStatus;
  pictures_dir: string | null;
  media_base_url: string;
}

export interface TagInfo { id: number; name: string; count: number }
export interface AlbumInfo { id: number; name: string; count: number; cover_id: number | null; cover_mtime: number | null; created_at: number }
export interface FolderInfo { root_id: number; dir: string; count: number }
export interface Place { lat: number; lon: number; count: number; cover_id: number; first: number; last: number }
export interface DupItem { id: number; path: string; mtime: number; taken_at: number; width: number | null; height: number | null }
export interface Duplicates { total_groups: number; wasted_bytes: number; groups: { hash: string; size: number; items: DupItem[] }[] }

export interface ImportRequest {
  sources: string[];
  root_id: number | null;
  template: string;
  mode: "copy" | "in_place";
  skip_duplicates: boolean;
}
export interface ImportPreview { total: number; photos: number; videos: number; bytes: number; samples: [string, string][] }
export interface Device { name: string; path: string; kind: string }

export const api = {
  overview: () => invoke<Overview>("get_overview"),
  addRoot: (path: string) => invoke<number>("add_root", { path }),
  removeRoot: (id: number) => invoke<void>("remove_root", { id }),
  rescan: (root_id: number | null = null) => invoke<void>("rescan", { root_id }),

  groups: (filter: Filter, group_by: GroupBy) => invoke<Group[]>("get_groups", { filter, group_by }),
  items: (filter: Filter, offset: number, limit: number) => invoke<Item[]>("get_items", { filter, offset, limit }),
  ids: (filter: Filter, offset: number, limit: number) => invoke<number[]>("get_ids", { filter, offset, limit }),
  media: (id: number) => invoke<Detail>("get_media", { id }),

  setFavorite: (ids: number[], value: boolean) => invoke<void>("set_favorite", { ids, value }),
  tags: () => invoke<TagInfo[]>("list_tags"),
  addTags: (ids: number[], names: string[]) => invoke<void>("add_tags", { ids, names }),
  removeTags: (ids: number[], tag_ids: number[]) => invoke<void>("remove_tags", { ids, tag_ids }),
  deleteTag: (id: number) => invoke<void>("delete_tag", { id }),

  albums: () => invoke<AlbumInfo[]>("list_albums"),
  createAlbum: (name: string, ids: number[] = []) => invoke<number>("create_album", { name, ids }),
  renameAlbum: (id: number, name: string) => invoke<void>("rename_album", { id, name }),
  deleteAlbum: (id: number) => invoke<void>("delete_album", { id }),
  addToAlbum: (album_id: number, ids: number[]) => invoke<number>("add_to_album", { album_id, ids }),
  removeFromAlbum: (album_id: number, ids: number[]) => invoke<void>("remove_from_album", { album_id, ids }),

  folders: () => invoke<FolderInfo[]>("list_folders"),
  places: () => invoke<Place[]>("list_places"),
  duplicates: (offset: number, limit: number) => invoke<Duplicates>("list_duplicates", { offset, limit }),

  config: () => invoke<Config>("get_config"),
  saveConfig: (config: Config) => invoke<{ restart_required: boolean }>("save_config", { config }),

  importPreview: (request: ImportRequest) => invoke<ImportPreview>("import_preview", { request }),
  startImport: (request: ImportRequest) => invoke<void>("start_import", { request }),
  cancelImport: () => invoke<void>("cancel_import"),
  exportItems: (ids: number[], dest: string) => invoke<number>("export_items", { ids, dest }),
  reveal: (id: number) => invoke<void>("reveal_item", { id }),
  openExternal: (id: number) => invoke<void>("open_item", { id }),
  devices: () => invoke<Device[]>("detect_devices"),
};

// --- lumen:// protocol URLs -------------------------------------------------

const isWindows = navigator.userAgent.includes("Windows");
const base = isWindows ? "http://lumen.localhost" : "lumen://localhost";

export function thumbUrl(id: number, size: "s" | "l", version: number, retry = 0): string {
  return `${base}/thumb/${size}/${id}?v=${version}${retry ? `&r=${retry}` : ""}`;
}

export function originalUrl(id: number, version: number): string {
  return `${base}/orig/${id}?v=${version}`;
}

// WebKitGTK can't stream <video> from custom schemes, so videos come from a
// token-protected loopback server (set from the overview at startup).
let mediaBase = "";
export function setMediaBase(url: string) { mediaBase = url; }
/** Live ffmpeg conversion to H.264/AAC MP4, starting `start` seconds in. Null when unavailable. */
export function streamUrl(id: number, start: number, version: number): string | null {
  return mediaBase ? `${mediaBase}/stream/${id}?start=${start.toFixed(3)}&v=${version}` : null;
}
export function videoUrl(id: number, version: number): string {
  return mediaBase ? `${mediaBase}/orig/${id}?v=${version}` : originalUrl(id, version);
}

// --- formatting ---------------------------------------------------------------

/** `taken_at` is local wall-clock time encoded as seconds since the epoch (UTC). */
export function takenDate(ts: number): Date {
  return new Date(ts * 1000);
}

export function formatTaken(ts: number, opts: Intl.DateTimeFormatOptions = { dateStyle: "medium", timeStyle: "short" }): string {
  return new Intl.DateTimeFormat(undefined, { ...opts, timeZone: "UTC" }).format(takenDate(ts));
}

export function formatGroupKey(key: string, groupBy: GroupBy): string {
  if (!key) return "";
  const [y, m, d] = key.split("-").map(Number);
  const date = new Date(Date.UTC(y, (m || 1) - 1, d || 1));
  const fmt = (o: Intl.DateTimeFormatOptions) => new Intl.DateTimeFormat(undefined, { ...o, timeZone: "UTC" }).format(date);
  if (groupBy === "year") return String(y);
  if (groupBy === "month") return fmt({ month: "long", year: "numeric" });
  const now = new Date();
  const sameYear = y === now.getFullYear();
  return fmt(sameYear ? { weekday: "short", month: "short", day: "numeric" } : { weekday: "short", month: "short", day: "numeric", year: "numeric" });
}

export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) { v /= 1024; i++; }
  return `${v.toFixed(v < 10 ? 1 : 0)} ${units[i]}`;
}

export function formatDuration(s: number | null): string {
  if (s == null || !isFinite(s)) return "";
  const t = Math.round(s);
  const h = Math.floor(t / 3600), m = Math.floor((t % 3600) / 60), sec = t % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return h ? `${h}:${pad(m)}:${pad(sec)}` : `${m}:${pad(sec)}`;
}

export const nf = new Intl.NumberFormat();

/** "YYYY-MM-DD" (from <input type=date>) → taken_at bounds. */
export function dayStart(v: string): number | null {
  if (!v) return null;
  const [y, m, d] = v.split("-").map(Number);
  return Date.UTC(y, m - 1, d) / 1000;
}
export function dayEnd(v: string): number | null {
  const s = dayStart(v);
  return s == null ? null : s + 86399;
}
