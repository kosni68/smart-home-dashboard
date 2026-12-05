import L from 'leaflet';
import 'leaflet/dist/leaflet.css';
import { useEffect, useRef } from 'react';
import { formatDateTime } from '@/lib/format';
import type { LocationPoint, LocationTracker } from '@/types/api';
import { formatMeters, formatSpeed } from './geo';

/** Position affichée tant qu'aucun téléphone n'a envoyé de relevé (centre de la France). */
const DEFAULT_VIEW: L.LatLngTuple = [46.6, 2.4];

export interface LocationMapProps {
  trackers: LocationTracker[];
  colors: Map<string, string>;
  selectedId: string | null;
  /** Trajet du téléphone sélectionné, du plus ancien relevé au plus récent. */
  track: LocationPoint[];
  /** Change quand la vue doit être recadrée (autre téléphone, autre jour). */
  fitKey: string;
  onSelect: (id: string) => void;
}

/** Texte brut dans un élément : les noms saisis ne sont jamais interprétés comme du HTML. */
function textElement(lines: string[]): HTMLElement {
  const root = document.createElement('div');
  lines.forEach((line, i) => {
    const el = document.createElement(i === 0 ? 'strong' : 'div');
    el.textContent = line;
    root.append(el);
  });
  return root;
}

function pointDetails(title: string, p: LocationPoint): HTMLElement {
  return textElement([
    title,
    formatDateTime(p.recorded_at),
    `Précision : ${formatMeters(p.accuracy, '± ')}`,
    `Vitesse : ${formatSpeed(p.speed)}`,
    `Altitude : ${formatMeters(p.altitude)}`,
    ...(p.battery !== null ? [`Batterie : ${p.battery} %`] : []),
  ]);
}

/**
 * Carte OpenStreetMap (Leaflet) : dernière position de chaque téléphone, avec
 * son rayon d'incertitude, et trajet du téléphone sélectionné.
 */
export function LocationMap({ trackers, colors, selectedId, track, fitKey, onSelect }: LocationMapProps) {
  const container = useRef<HTMLDivElement>(null);
  const map = useRef<L.Map | null>(null);
  const layers = useRef<L.LayerGroup | null>(null);
  const fitted = useRef<string | null>(null);
  const select = useRef(onSelect);
  select.current = onSelect;

  useEffect(() => {
    if (!container.current) return;
    const m = L.map(container.current, { preferCanvas: true, zoomControl: true }).setView(DEFAULT_VIEW, 5);
    L.tileLayer('https://tile.openstreetmap.org/{z}/{x}/{y}.png', {
      maxZoom: 19,
      attribution: '&copy; <a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noreferrer">OpenStreetMap</a>',
      // Le site n'envoie aucun référent (same-origin) ; OpenStreetMap en exige un pour ses tuiles.
      referrerPolicy: 'strict-origin-when-cross-origin',
    }).addTo(m);
    layers.current = L.layerGroup().addTo(m);
    map.current = m;
    // La carte peut naître dans un conteneur encore sans taille (onglet, grille).
    const resize = new ResizeObserver(() => m.invalidateSize());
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
    const bounds: L.LatLngExpression[] = [];

    const selectedColor = (selectedId && colors.get(selectedId)) || '#2563eb';
    if (track.length > 0) {
      const line = track.map((p): L.LatLngTuple => [p.latitude, p.longitude]);
      L.polyline(line, { color: selectedColor, weight: 4, opacity: 0.75 }).addTo(group);
      for (const p of track) {
        L.circleMarker([p.latitude, p.longitude], { radius: 3, color: selectedColor, weight: 1, fillOpacity: 0.9 })
          .bindPopup(pointDetails('Relevé', p))
          .addTo(group);
      }
      bounds.push(...line);
    }

    for (const t of trackers) {
      const p = t.last_point;
      if (!p) continue;
      const color = colors.get(t.id) ?? '#2563eb';
      const selected = t.id === selectedId;
      if (p.accuracy !== null && p.accuracy > 0) {
        L.circle([p.latitude, p.longitude], { radius: p.accuracy, color, weight: 1, opacity: 0.4, fillOpacity: 0.08, interactive: false }).addTo(group);
      }
      L.circleMarker([p.latitude, p.longitude], {
        radius: selected ? 10 : 8,
        color: '#ffffff',
        weight: 3,
        fillColor: color,
        fillOpacity: 1,
      })
        .bindTooltip(textElement([t.name]), { permanent: true, direction: 'top', offset: [0, -10] })
        .bindPopup(pointDetails(t.name, p))
        .on('click', () => select.current(t.id))
        .addTo(group);
      if (selected || track.length === 0) bounds.push([p.latitude, p.longitude]);
    }

    // Recadrage seulement au changement de téléphone ou de jour : une nouvelle
    // position reçue en direct ne fait pas perdre le zoom choisi.
    if (fitted.current !== fitKey && bounds.length > 0) {
      fitted.current = fitKey;
      m.fitBounds(L.latLngBounds(bounds), { padding: [40, 40], maxZoom: 16 });
    }
  }, [trackers, colors, selectedId, track, fitKey]);

  return <div ref={container} className="location-map h-full min-h-80 w-full" role="region" aria-label="Carte des positions" />;
}
