<script lang="ts">
  // GPS-tagged items clustered into ~11 km cells. No map tiles / network.
  import { api, nf, thumbUrl, formatTaken, type Place } from "../api";
  import { app, setView, errorToast } from "../store.svelte";
  import Icon from "../components/Icon.svelte";

  let places = $state<Place[]>([]);
  let loaded = $state(false);

  $effect(() => {
    void app.libraryVersion;
    api.places().then((p) => { places = p; loaded = true; }).catch(errorToast);
  });

  const fmt = (lat: number, lon: number) =>
    `${Math.abs(lat).toFixed(1)}° ${lat >= 0 ? "N" : "S"}, ${Math.abs(lon).toFixed(1)}° ${lon >= 0 ? "E" : "W"}`;

  // Tiny equirectangular "map" of all clusters for orientation.
  const W = 720, H = 360;
  const px = (lon: number) => ((lon + 180) / 360) * W;
  const py = (lat: number) => ((90 - lat) / 180) * H;
  const maxCount = $derived(Math.max(1, ...places.map((p) => p.count)));
</script>

<div class="toolbar"><h1>Places</h1></div>

<div class="scroll">
  {#if loaded && places.length === 0}
    <div class="empty">
      <Icon name="pin" size={48} />
      <h2>No locations yet</h2>
      <p>Photos and videos with GPS coordinates in their metadata will appear here.</p>
    </div>
  {:else if places.length}
    <svg class="map" viewBox="0 0 {W} {H}" role="img" aria-label="Locations">
      <rect width={W} height={H} fill="var(--panel-2)" rx="10" />
      {#each [-60, -30, 0, 30, 60] as lat (lat)}
        <line x1="0" x2={W} y1={py(lat)} y2={py(lat)} class="grid" />
      {/each}
      {#each [-120, -60, 0, 60, 120] as lon (lon)}
        <line y1="0" y2={H} x1={px(lon)} x2={px(lon)} class="grid" />
      {/each}
      {#each places as p (p.lat + "," + p.lon)}
        <circle
          cx={px(p.lon)} cy={py(p.lat)}
          r={3 + 9 * Math.sqrt(p.count / maxCount)}
          class="dot"
          role="button"
          tabindex="-1"
          onclick={() => setView({ kind: "place", lat: p.lat, lon: p.lon })}
          onkeydown={() => {}}
        ><title>{fmt(p.lat, p.lon)} — {p.count} items</title></circle>
      {/each}
    </svg>

    <div class="cards">
      {#each places as p (p.lat + "," + p.lon)}
        <button class="card" onclick={() => setView({ kind: "place", lat: p.lat, lon: p.lon })}>
          <img src={thumbUrl(p.cover_id, "s", 0)} alt="" />
          <div class="meta">
            <div class="coords">{fmt(p.lat, p.lon)}</div>
            <div class="muted">{nf.format(p.count)} items · {formatTaken(p.first, { year: "numeric", month: "short" })}{p.first !== p.last ? ` – ${formatTaken(p.last, { year: "numeric", month: "short" })}` : ""}</div>
          </div>
        </button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .toolbar { display: flex; align-items: center; padding: 12px 20px; border-bottom: 1px solid var(--border); min-height: 59px; }
  h1 { margin: 0; font-size: 20px; font-weight: 600; }
  .scroll { flex: 1; overflow-y: auto; padding: 20px; }
  .map { width: 100%; max-width: 900px; display: block; margin: 0 auto 24px; }
  .grid { stroke: var(--border); stroke-width: 1; }
  .dot { fill: var(--accent); fill-opacity: 0.65; stroke: white; stroke-width: 1; cursor: pointer; }
  .dot:hover { fill-opacity: 1; }
  .cards { display: grid; grid-template-columns: repeat(auto-fill, minmax(260px, 1fr)); gap: 12px; }
  .card { display: flex; gap: 12px; align-items: center; background: var(--panel); border: 1px solid var(--border); border-radius: 10px; padding: 8px; color: var(--text); text-align: left; }
  .card:hover { border-color: var(--accent); }
  .card img { width: 64px; height: 64px; object-fit: cover; border-radius: 6px; background: var(--panel-2); }
  .coords { font-weight: 600; font-size: 14px; }
  .muted { color: var(--muted); font-size: 12px; margin-top: 2px; }
  .empty { display: flex; flex-direction: column; align-items: center; color: var(--muted); gap: 8px; padding: 80px 20px; text-align: center; }
  .empty h2 { margin: 8px 0 0; color: var(--text); font-weight: 500; font-size: 18px; }
  .empty p { margin: 0; max-width: 420px; line-height: 1.5; }
</style>
