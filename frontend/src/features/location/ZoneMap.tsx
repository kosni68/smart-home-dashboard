import L from 'leaflet';
import 'leaflet/dist/leaflet.css';
import { useEffect, useRef } from 'react';
import type { GeoPoint, LocationTracker } from '@/types/api';
import { trackerColors } from './geo';

export interface ZoneMapProps {
  /** Centre de la zone (absent : zone non définie, faute de position de la maison). */
  center: GeoPoint | null;
  radiusMeters: number;
  /** Position de la maison, repérée sur la carte. */
  home: GeoPoint | null;
  trackers: LocationTracker[];
  /** Clic sur la carte : nouveau centre (zone autour d'un lieu choisi). */
  onPick?: (point: GeoPoint) => void;
}

// Sans animation : une carte retirée pendant un zoom animé (changement d'étape) lèverait une erreur.
const FIT: L.FitBoundsOptions = { padding: [24, 24], maxZoom: 17, animate: false };

/** Libellé en texte brut : les noms saisis ne sont jamais interprétés comme du HTML. */
function label(text: string): HTMLElement {
  const el = document.createElement('span');
  el.textContent = text;
  return el;
}

/**
 * Carte OpenStreetMap d'une zone de scénario : cercle de la zone, maison et
 * dernière position de chaque téléphone ; un clic place le centre si `onPick`
 * est fourni.
 */
export function ZoneMap({ center, radiusMeters, home, trackers, onPick }: ZoneMapProps) {
  const container = useRef<HTMLDivElement>(null);
  const map = useRef<L.Map | null>(null);
  const layers = useRef<L.LayerGroup | null>(null);
  const fitted = useRef<string | null>(null);
  const zone = useRef<L.LatLngBounds | null>(null);
  const pick = useRef(onPick);
  pick.current = onPick;

  useEffect(() => {
    if (!container.current) return;
    // Rendu SVG (quelques formes seulement) : pas de canevas à redessiner après le retrait de la carte.
    const m = L.map(container.current, { zoomControl: true }).setView([46.6, 2.4], 5);
    L.tileLayer('https://tile.openstreetmap.org/{z}/{x}/{y}.png', {
      maxZoom: 19,
      attribution: '&copy; <a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noreferrer">OpenStreetMap</a>',
      // Le site n'envoie aucun référent (same-origin) ; OpenStreetMap en exige un pour ses tuiles.
      referrerPolicy: 'strict-origin-when-cross-origin',
    }).addTo(m);
    m.on('click', (e: L.LeafletMouseEvent) => pick.current?.({ latitude: Number(e.latlng.lat.toFixed(6)), longitude: Number(e.latlng.lng.toFixed(6)) }));
    layers.current = L.layerGroup().addTo(m);
    map.current = m;
    // Carte née dans un panneau encore sans taille : zone recadrée à sa première taille réelle.
    const resize = new ResizeObserver(() => {
      const size = m.getSize();
      m.invalidateSize();
      if ((size.x === 0 || size.y === 0) && zone.current) m.fitBounds(zone.current, FIT);
    });
    resize.observe(container.current);
    return () => {
      resize.disconnect();
      m.remove();
      map.current = null;
      layers.current = null;
      fitted.current = null;
    };
  }, []);

  useEffect(() => {
    const m = map.current;
    const group = layers.current;
    if (!m || !group) return;
    group.clearLayers();
    m.getContainer().style.cursor = onPick ? 'crosshair' : '';

    if (home) {
      L.circleMarker([home.latitude, home.longitude], { radius: 6, color: '#ffffff', weight: 2, fillColor: '#111827', fillOpacity: 1, interactive: false })
        .bindTooltip(label('Maison'), { permanent: true, direction: 'bottom', offset: [0, 6] })
        .addTo(group);
    }
    const colors = trackerColors(trackers);
    for (const t of trackers) {
      const p = t.last_point;
      if (!p) continue;
      L.circleMarker([p.latitude, p.longitude], { radius: 7, color: '#ffffff', weight: 2, fillColor: colors.get(t.id) ?? '#2563eb', fillOpacity: 1, interactive: false })
        .bindTooltip(label(t.name), { permanent: true, direction: 'top', offset: [0, -8] })
        .addTo(group);
    }
    if (center) {
      const circle = L.circle([center.latitude, center.longitude], { radius: radiusMeters, color: '#d97706', weight: 2, fillOpacity: 0.12, interactive: false }).addTo(group);
      // Recadrage seulement quand la zone change : une position reçue en direct ne déplace pas la vue.
      const key = `${center.latitude},${center.longitude},${radiusMeters}`;
      zone.current = circle.getBounds();
      if (fitted.current !== key) {
        fitted.current = key;
        m.fitBounds(zone.current, FIT);
      }
    } else {
      zone.current = null;
    }
  }, [center, radiusMeters, home, trackers, onPick]);

  return <div ref={container} className="location-map h-56 w-full overflow-hidden rounded-lg border border-line" role="region" aria-label="Carte de la zone" />;
}
