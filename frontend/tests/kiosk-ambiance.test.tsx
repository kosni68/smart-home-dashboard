import { render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';
import { burnInPosition, defaultKioskPrefs, loadKioskPrefs } from '@/features/kiosk/kiosk';
import { KioskSky, arcTop } from '@/features/kiosk/KioskSky';
import { dayPhase, isNightAt, resetHomePosition, setHomePosition, skyProgress, sunSchedule, sunTimes } from '@/lib/sun';
import { KioskPage } from '@/pages/KioskPage';
import { mockFetch, renderWithProviders } from './utils';

const at = (h: number, m = 0) => new Date(2026, 10, 21, h, m);
const schedule = { rise: 7 * 60 + 30, set: 17 * 60, known: true };

afterEach(() => {
  resetHomePosition();
  localStorage.removeItem('shd-sun');
  localStorage.removeItem('shd-kiosk');
});

describe('heures du soleil', () => {
  it('calcule le lever et le coucher à Paris à une ou deux minutes près', () => {
    // Solstice d'été : lever vers 3 h 47 et coucher vers 19 h 58 (UTC).
    const { sunrise, sunset } = sunTimes(new Date(Date.UTC(2026, 5, 21, 12)), 48.8566, 2.3522);
    const utcMinutes = (d: Date) => d.getUTCHours() * 60 + d.getUTCMinutes();
    expect(Math.abs(utcMinutes(sunrise!) - (3 * 60 + 47))).toBeLessThanOrEqual(3);
    expect(Math.abs(utcMinutes(sunset!) - (19 * 60 + 58))).toBeLessThanOrEqual(3);
  });

  it('ne donne ni lever ni coucher pendant la nuit polaire', () => {
    expect(sunTimes(new Date(Date.UTC(2026, 11, 21, 12)), 78.2, 15.6)).toEqual({ sunrise: null, sunset: null });
  });

  it('retombe sur 7 h et 20 h sans position, puis garde la position pour le prochain chargement', () => {
    expect(sunSchedule(at(12))).toMatchObject({ rise: 420, set: 1200, known: false });
    setHomePosition(48.8566, 2.3522);
    expect(sunSchedule(at(12)).known).toBe(true);
    const cache = JSON.parse(localStorage.getItem('shd-sun')!) as { latitude: number; rise: number; set: number };
    expect(cache).toMatchObject({ latitude: 48.8566, rise: expect.any(Number), set: expect.any(Number) });
    setHomePosition(null, 2);
    expect(JSON.parse(localStorage.getItem('shd-sun')!)).toMatchObject({ latitude: 48.8566 });
  });

  it("découpe la journée en nuit, aube, jour et crépuscule", () => {
    expect(dayPhase(at(3), schedule)).toBe('night');
    expect(dayPhase(at(7, 10), schedule)).toBe('dawn');
    expect(dayPhase(at(12), schedule)).toBe('day');
    expect(dayPhase(at(17, 20), schedule)).toBe('dusk');
    expect(dayPhase(at(22), schedule)).toBe('night');
    expect(isNightAt(at(7), schedule)).toBe(true);
    expect(isNightAt(at(8), schedule)).toBe(false);
    expect(isNightAt(at(17), schedule)).toBe(true);
  });

  it("suit l'avancement du soleil et de la nuit", () => {
    expect(skyProgress(at(7, 30), schedule)).toEqual({ night: false, progress: 0 });
    expect(skyProgress(at(12, 15), schedule).progress).toBeCloseTo(0.5, 2);
    expect(skyProgress(at(17), schedule)).toEqual({ night: true, progress: 0 });
    expect(skyProgress(at(7, 29), schedule).progress).toBeGreaterThan(0.99);
    expect(arcTop(0)).toBe(40);
    expect(arcTop(0.5)).toBe(10);
  });
});

describe('ciel du kiosque', () => {
  it("teinte le ciel selon l'heure et ajoute la pluie, la neige ou l'orage", () => {
    const { container, rerender } = render(<KioskSky now={at(12).getTime()} weatherCode={0} />);
    const sky = container.querySelector('.kiosk-sky')!;
    expect(sky).toHaveAttribute('data-phase', 'day');
    expect(sky).toHaveAttribute('aria-hidden', 'true');
    expect(container.querySelector('.sky-sun')).not.toBeNull();
    expect(container.querySelector('.sky-rain')).toBeNull();
    rerender(<KioskSky now={at(23).getTime()} weatherCode={63} />);
    expect(sky).toHaveAttribute('data-phase', 'night');
    expect(container.querySelector('.sky-moon')).not.toBeNull();
    expect(container.querySelector('.sky-rain')).not.toBeNull();
    rerender(<KioskSky now={at(12).getTime()} weatherCode={73} />);
    expect(container.querySelectorAll('.sky-snow')).toHaveLength(2);
    rerender(<KioskSky now={at(12).getTime()} weatherCode={95} />);
    expect(container.querySelector('.sky-lightning')).not.toBeNull();
  });

  it('est activé par défaut et peut être coupé par appareil', () => {
    expect(defaultKioskPrefs.sky).toBe(true);
    localStorage.setItem('shd-kiosk', JSON.stringify({ sky: false }));
    expect(loadKioskPrefs().sky).toBe(false);
  });
});

describe('veille du kiosque', () => {
  it("déplace l'horloge chaque minute, sans jamais la sortir de l'écran", () => {
    const base = at(2).getTime();
    const spots = Array.from({ length: 60 }, (_, i) => burnInPosition(base + i * 60_000));
    for (const s of spots) {
      expect(s.x).toBeGreaterThanOrEqual(10);
      expect(s.x).toBeLessThanOrEqual(90);
      expect(s.y).toBeGreaterThanOrEqual(12);
      expect(s.y).toBeLessThanOrEqual(88);
    }
    expect(new Set(spots.map((s) => `${s.x},${s.y}`)).size).toBeGreaterThan(30);
    expect(burnInPosition(base + 5_000)).toEqual(burnInPosition(base + 50_000));
  });

  it("place l'horloge de veille par sa position et son décalage opposé", () => {
    const now = new Date();
    const hhmm = (d: Date) => `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
    localStorage.setItem(
      'shd-kiosk',
      JSON.stringify({ nightEnabled: true, nightStart: hhmm(new Date(now.getTime() - 60_000)), nightEnd: hhmm(new Date(now.getTime() + 2 * 3600_000)) }),
    );
    mockFetch({});
    renderWithProviders(<KioskPage />, { role: 'viewer' });
    const clock = screen.getByTestId('sleep-clock');
    const { x, y } = burnInPosition(Date.now());
    expect(clock.style.left).toBe(`${x}%`);
    expect(clock.style.top).toBe(`${y}%`);
    expect(clock.style.translate).toBe(`-${x}% -${y}%`);
  });
});
