import { describe, expect, it } from 'vitest';
import { MAX_ZOOM, NO_ZOOM, clampView, zoomAround, type ZoomBox } from '@/features/cameras/zoom';

// Lecteur 1600×900 en plein écran, flux principal 4K au même format.
const box: ZoomBox = { width: 1600, height: 900, videoWidth: 3840, videoHeight: 2160 };

describe('zoom du lecteur', () => {
  it('garde sous le curseur le point visé', () => {
    const at = { x: 400, y: 300 };
    const view = zoomAround(NO_ZOOM, 2, at, at, box);
    expect(view).toEqual({ scale: 2, x: -400, y: -300 });
    // Le point de l'image sous le curseur n'a pas bougé.
    expect((at.x - view.x) / view.scale).toBe(at.x);
    expect((at.y - view.y) / view.scale).toBe(at.y);
  });

  it("ne laisse pas sortir l'image du cadre en la déplaçant", () => {
    const view = zoomAround(NO_ZOOM, 2, { x: 800, y: 450 }, { x: 800, y: 450 }, box);
    expect(zoomAround(view, 1, { x: 0, y: 0 }, { x: 5000, y: 5000 }, box)).toEqual({ scale: 2, x: 0, y: 0 });
    expect(zoomAround(view, 1, { x: 0, y: 0 }, { x: -5000, y: -5000 }, box)).toEqual({ scale: 2, x: -1600, y: -900 });
  });

  it("centre l'image plus étroite que le lecteur tant qu'elle n'en couvre pas la largeur", () => {
    // Image 4:3 dans un lecteur 16:9 : bandes noires de 200 px de chaque côté sans zoom.
    const narrow: ZoomBox = { width: 1600, height: 900, videoWidth: 640, videoHeight: 480 };
    const view = clampView({ scale: 1.2, x: 500, y: 500 }, narrow);
    // Largeur 1 440 px : centrée ; hauteur 1 080 px : bornée au cadre.
    expect(view.x).toBeCloseTo((1600 - 1200 * 1.2) / 2 - 200 * 1.2);
    expect(view.y).toBe(0);
    // Assez agrandie pour couvrir la largeur, elle se déplace jusqu'aux bords de l'image (et non du lecteur).
    const wide = clampView({ scale: 2, x: 0, y: 0 }, narrow);
    expect(wide.x).toBe(-400);
  });

  it('borne le facteur de zoom', () => {
    const center = { x: 800, y: 450 };
    expect(zoomAround(NO_ZOOM, 100, center, center, box).scale).toBe(MAX_ZOOM);
    expect(zoomAround({ scale: 2, x: -800, y: -450 }, 0.1, center, center, box)).toEqual(NO_ZOOM);
    // Un pincement qui finit tout près de la taille normale y revient.
    expect(zoomAround(NO_ZOOM, 1.01, center, center, box)).toEqual(NO_ZOOM);
  });

  it('suit les deux doigts : zoom et déplacement à la fois', () => {
    const view = zoomAround(NO_ZOOM, 2, { x: 800, y: 450 }, { x: 900, y: 500 }, box);
    expect(view.scale).toBe(2);
    // Le point de l'image pincé en (800, 450) se retrouve sous les doigts en (900, 500).
    expect(900 - 800 * 2).toBe(view.x);
    expect(500 - 450 * 2).toBe(view.y);
  });

  it("ne zoome pas tant que la taille du lecteur est inconnue", () => {
    expect(clampView({ scale: 2, x: 0, y: 0 }, { width: 0, height: 0, videoWidth: 0, videoHeight: 0 })).toEqual(NO_ZOOM);
  });
});
