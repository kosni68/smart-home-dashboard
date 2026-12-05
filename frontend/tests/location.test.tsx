import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { dayBounds, distanceMeters, formatDistance, formatSpeed, trackDistance } from '@/features/location/geo';
import type { LocationMapProps } from '@/features/location/LocationMap';
import { LocationSettings } from '@/features/settings/LocationSettings';
import { LocationPage } from '@/pages/LocationPage';
import type { LocationPoint, LocationTracker } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

// Leaflet a besoin d'un vrai navigateur (canvas, tailles) : carte simulée.
vi.mock('@/features/location/LocationMap', () => ({
  LocationMap: ({ trackers, track, selectedId }: LocationMapProps) => (
    <div data-testid="carte">
      {trackers.length} téléphone(s), {track.length} relevé(s), sélection {selectedId}
    </div>
  ),
}));

afterEach(() => vi.unstubAllGlobals());

function point(overrides: Partial<LocationPoint> = {}): LocationPoint {
  return {
    recorded_at: new Date(Date.now() - 3 * 60_000).toISOString(),
    latitude: 47.7508,
    longitude: 7.3359,
    altitude: 268,
    speed: 12.5,
    bearing: 90,
    accuracy: 8,
    battery: 81,
    ...overrides,
  };
}

function tracker(overrides: Partial<LocationTracker> = {}): LocationTracker {
  return {
    id: 't1',
    name: 'Téléphone de Léa',
    enabled: true,
    created_at: '2026-12-01T10:00:00Z',
    last_seen_at: new Date().toISOString(),
    app_version: '0.1.0',
    last_point: point(),
    ...overrides,
  };
}

describe('calculs de position', () => {
  it('mesure les distances à vol d’oiseau', () => {
    const paris = { latitude: 48.8566, longitude: 2.3522 };
    const lyon = { latitude: 45.764, longitude: 4.8357 };
    expect(distanceMeters(paris, lyon) / 1000).toBeCloseTo(391.5, 0);
    expect(formatDistance(850)).toBe('850 m');
    expect(formatDistance(2_345)).toBe('2,3 km');
  });

  it('ignore les relevés imprécis dans la longueur d’un trajet', () => {
    const a = point({ latitude: 47.75, longitude: 7.33 });
    const far = point({ latitude: 47.8, longitude: 7.4, accuracy: 900 });
    const b = point({ latitude: 47.751, longitude: 7.33 });
    expect(trackDistance([a, far, b])).toBeCloseTo(111, 0);
  });

  it('convertit les vitesses et borne la journée locale', () => {
    expect(formatSpeed(12.5)).toBe('45 km/h');
    expect(formatSpeed(null)).toBe('—');
    const { from, to } = dayBounds('2026-12-05');
    expect(new Date(to).getTime() - new Date(from).getTime()).toBe(24 * 3600 * 1000);
    expect(new Date(from).getDate()).toBe(5);
  });
});

describe('page Localisation', () => {
  it('affiche la dernière position et le trajet du téléphone', async () => {
    const trackFetch = vi.fn(() => ({
      tracker_id: 't1',
      from: '2026-12-05T00:00:00Z',
      to: '2026-12-06T00:00:00Z',
      points: [point({ latitude: 47.75, longitude: 7.33 }), point({ latitude: 47.76, longitude: 7.33 })],
      truncated: false,
    }));
    mockFetch({
      '/location/trackers': [tracker(), tracker({ id: 't2', name: 'Téléphone pro', enabled: false, last_point: null, last_seen_at: null })],
      '/location/trackers/t1/points': trackFetch,
    });
    renderWithProviders(<LocationPage />);

    const list = await screen.findByRole('list', { name: 'Téléphones suivis' });
    const lea = within(list).getByRole('button', { name: /Téléphone de Léa/ });
    expect(lea).toHaveAttribute('aria-pressed', 'true');
    expect(lea).toHaveTextContent('Position il y a 3 min');
    expect(lea).toHaveTextContent('45 km/h');
    expect(lea).toHaveTextContent('81 %');
    expect(within(list).getByRole('button', { name: /Téléphone pro/ })).toHaveTextContent('Suivi désactivé');
    expect(await screen.findByText('2 relevés · 1,1 km parcourus')).toBeInTheDocument();
    expect(screen.getByTestId('carte')).toHaveTextContent('2 téléphone(s), 2 relevé(s), sélection t1');
    expect(screen.getByRole('link', { name: /Gérer les téléphones/ })).toHaveAttribute('href', '/settings?tab=location');
  });

  it('invite à ajouter un téléphone quand aucun n’est suivi', async () => {
    mockFetch({ '/location/trackers': [] });
    renderWithProviders(<LocationPage />, { role: 'viewer' });
    expect(await screen.findByText('Aucun téléphone suivi')).toBeInTheDocument();
    expect(screen.queryByRole('link', { name: /Gérer les téléphones/ })).not.toBeInTheDocument();
  });
});

describe('Configuration › Localisation', () => {
  it('ajoute un téléphone et affiche une seule fois sa configuration', async () => {
    const token = 'ab'.repeat(32);
    const create = vi.fn((init?: RequestInit) => {
      expect(JSON.parse(String(init?.body))).toEqual({ name: 'Téléphone de Léa', server_url: window.location.origin });
      return {
        tracker: tracker({ last_point: null, last_seen_at: null }),
        setup: { token, server_url: 'http://localhost:3000', link: `shd-localisation://setup?token=${token}`, qr_svg: '<svg xmlns="http://www.w3.org/2000/svg"></svg>' },
      };
    });
    mockFetch({ 'GET /location/trackers': [], 'POST /location/trackers': create });
    renderWithProviders(<LocationSettings />);

    await userEvent.type(await screen.findByLabelText('Nom du téléphone'), 'Téléphone de Léa');
    await userEvent.click(screen.getByRole('button', { name: 'Ajouter' }));

    const dialog = await screen.findByRole('dialog', { name: 'Configurer « Téléphone de Léa »' });
    expect(create).toHaveBeenCalledOnce();
    expect(within(dialog).getByRole('img', { name: /QR code de configuration/ })).toHaveAttribute('src', expect.stringMatching(/^data:image\/svg\+xml/));
    expect(within(dialog).getByRole('link', { name: 'ce lien de configuration' })).toHaveAttribute('href', `shd-localisation://setup?token=${token}`);
    expect(within(dialog).getByText(token)).toBeInTheDocument();
    await userEvent.click(within(dialog).getByRole('button', { name: 'Terminé' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(screen.queryByText(token)).not.toBeInTheDocument();
  });

  it('met le suivi en pause et supprime un téléphone après confirmation', async () => {
    const update = vi.fn((init?: RequestInit) => ({ ...tracker(), ...JSON.parse(String(init?.body)) }));
    const remove = vi.fn(() => new Response(null, { status: 204 }));
    mockFetch({ 'GET /location/trackers': [tracker()], 'PUT /location/trackers/t1': update, 'DELETE /location/trackers/t1': remove });
    renderWithProviders(<LocationSettings />);

    await userEvent.click(await screen.findByRole('switch', { name: 'Suivi actif' }));
    await waitFor(() => expect(update).toHaveBeenCalledOnce());
    expect(JSON.parse(String(update.mock.calls[0]![0]!.body))).toEqual({ name: 'Téléphone de Léa', enabled: false });

    await userEvent.click(screen.getByRole('button', { name: 'Supprimer' }));
    const confirm = await screen.findByRole('alertdialog', { name: 'Supprimer « Téléphone de Léa » ?' });
    expect(remove).not.toHaveBeenCalled();
    await userEvent.click(within(confirm).getByRole('button', { name: 'Supprimer' }));
    await waitFor(() => expect(remove).toHaveBeenCalledOnce());
  });
});
