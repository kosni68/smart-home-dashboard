/** Zoom du lecteur en plein écran : facteur d'agrandissement et décalage de l'image, en pixels du lecteur. */
export type ZoomView = { scale: number; x: number; y: number };

/** Dimensions du lecteur et définition native de l'image (0 si encore inconnue). */
export type ZoomBox = { width: number; height: number; videoWidth: number; videoHeight: number };

export type Point = { x: number; y: number };

export const MAX_ZOOM = 8;
/** Pas des boutons et du clavier. */
export const ZOOM_STEP = 1.5;
export const NO_ZOOM: ZoomView = { scale: 1, x: 0, y: 0 };

/** En dessous, le zoom est annulé (fin d'un pincement imprécis). */
const SNAP_TO_FIT = 1.02;

/** Image affichée sans zoom (object-contain : bandes noires si son format diffère de celui du lecteur). */
function imageRect({ width, height, videoWidth, videoHeight }: ZoomBox) {
  if (videoWidth <= 0 || videoHeight <= 0) return { left: 0, top: 0, width, height };
  const ratio = Math.min(width / videoWidth, height / videoHeight);
  const w = videoWidth * ratio;
  const h = videoHeight * ratio;
  return { left: (width - w) / 2, top: (height - h) / 2, width: w, height: h };
}

/** Décalage sur un axe : l'image couvre le lecteur sans laisser de vide, ou reste centrée si elle est plus petite. */
function clampAxis(offset: number, scale: number, size: number, start: number, length: number) {
  const scaled = length * scale;
  if (scaled <= size) return (size - scaled) / 2 - start * scale;
  return Math.min(0 - start * scale, Math.max(size - (start + length) * scale, offset));
}

/** Ramène le zoom dans ses bornes et l'image dans le lecteur. */
export function clampView(view: ZoomView, box: ZoomBox): ZoomView {
  const scale = Math.min(MAX_ZOOM, view.scale);
  if (scale < SNAP_TO_FIT || box.width <= 0 || box.height <= 0) return NO_ZOOM;
  const rect = imageRect(box);
  return {
    scale,
    x: clampAxis(view.x, scale, box.width, rect.left, rect.width),
    y: clampAxis(view.y, scale, box.height, rect.top, rect.height),
  };
}

/**
 * Zoom de `factor` depuis `view` : le point de l'image situé sous `from` vient sous `to`.
 * Avec `from` = `to`, zoom centré sur ce point (molette, double-clic) ; avec `factor` = 1, déplacement.
 */
export function zoomAround(view: ZoomView, factor: number, from: Point, to: Point, box: ZoomBox): ZoomView {
  const scale = Math.min(MAX_ZOOM, Math.max(1, view.scale * factor));
  const k = scale / view.scale;
  return clampView({ scale, x: to.x - (from.x - view.x) * k, y: to.y - (from.y - view.y) * k }, box);
}

export function sameView(a: ZoomView, b: ZoomView): boolean {
  return a.scale === b.scale && a.x === b.x && a.y === b.y;
}
