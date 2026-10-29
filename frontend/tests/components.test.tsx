import { screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { ApiError } from '@/api/client';
import { AdminOnly } from '@/components/AdminOnly';
import { EmptyState, ErrorState, LoadingState, NotConfigured } from '@/components/states';
import { SensorCard } from '@/features/sensors/SensorCard';
import { renderWithProviders, sensor } from './utils';

describe('états d’affichage', () => {
  it('annonce le chargement', () => {
    renderWithProviders(<LoadingState label="Chargement des capteurs" />);
    expect(screen.getByRole('status')).toHaveTextContent('Chargement des capteurs');
  });

  it('affiche une erreur compréhensible avec réessai', async () => {
    const retry = vi.fn();
    renderWithProviders(<ErrorState error={new ApiError(503, 'unavailable', 'Base de données indisponible')} onRetry={retry} />);
    expect(screen.getByRole('alert')).toHaveTextContent('Base de données indisponible');
    await userEvent.click(screen.getByRole('button', { name: /réessayer/i }));
    expect(retry).toHaveBeenCalledOnce();
  });

  it('signale un module non configuré sans données fictives', () => {
    renderWithProviders(<NotConfigured title="En attente de configuration" description="Aucune source" steps={['Étape 1']} link={{ to: '/settings', label: 'Configurer' }} />);
    expect(screen.getByText('En attente de configuration')).toBeInTheDocument();
    expect(screen.getByRole('link', { name: /configurer/i })).toHaveAttribute('href', '/settings');
  });

  it('affiche un état vide', () => {
    renderWithProviders(<EmptyState title="Aucune alerte active" />);
    expect(screen.getByText('Aucune alerte active')).toBeInTheDocument();
  });
});

describe('carte capteur', () => {
  it('affiche température, humidité, pièce et fraîcheur', () => {
    renderWithProviders(<SensorCard sensor={sensor()} />);
    expect(screen.getByText('Salon')).toBeInTheDocument();
    expect(screen.getByText('21,7 °C')).toBeInTheDocument();
    expect(screen.getByText('48 %')).toBeInTheDocument();
    expect(screen.getByText('À jour')).toBeInTheDocument();
    expect(screen.getByText(/dernière mesure/i)).toHaveTextContent("à l'instant");
  });

  it('signale une mesure ancienne selon le seuil du capteur', () => {
    const old = new Date(Date.now() - 2 * 3600_000).toISOString();
    const s = sensor({ last_update: old, readings: sensor().readings.map((r) => ({ ...r, ts: old })) });
    renderWithProviders(<SensorCard sensor={s} />);
    expect(screen.getByText('Données anciennes')).toBeInTheDocument();
  });

  it('signale un capteur présumé hors ligne', () => {
    const old = new Date(Date.now() - 5 * 3600_000).toISOString();
    const s = sensor({ last_update: old, readings: sensor().readings.map((r) => ({ ...r, ts: old })) });
    renderWithProviders(<SensorCard sensor={s} />);
    expect(screen.getByText('Hors ligne (présumé)')).toBeInTheDocument();
  });

  it('distingue un topic muet', () => {
    const s = sensor({
      readings: [],
      last_update: null,
      health: 'no_data',
      bindings: [
        {
          id: 'b1',
          topic: 'ShellyHTG3/salon',
          filter: 'ShellyHTG3/salon/#',
          include_subtopics: true,
          enabled: true,
          decoder_format: 'auto',
          decoder_error: null,
          stale_after_seconds: 3600,
          offline_after_seconds: 10800,
          message_count: 0,
          valid_count: 0,
          ignored_count: 0,
          error_count: 0,
          last_message_at: null,
          last_topic: null,
          last_valid_at: null,
          last_error: null,
          last_error_at: null,
          last_ignored_reason: null,
        },
      ],
    });
    renderWithProviders(<SensorCard sensor={s} />);
    expect(screen.getByText('Aucune donnée reçue')).toBeInTheDocument();
    expect(screen.getByText(/ShellyHTG3\/salon\/#/)).toBeInTheDocument();
  });

  it('affiche un message invalide', () => {
    renderWithProviders(<SensorCard sensor={sensor({ health: 'invalid' })} />);
    expect(screen.getByText('Messages invalides')).toBeInTheDocument();
  });

  it('affiche l’état d’un détecteur de fumée et signale une alarme', () => {
    const detector = (value: number, ts = new Date().toISOString()) =>
      sensor({
        name: 'Détecteur cuisine',
        room_name: 'Cuisine',
        last_update: ts,
        readings: [
          { ...sensor().readings[0]!, kind: 'smoke', value, unit: '', ts },
          { ...sensor().readings[0]!, kind: 'battery', value: 93, unit: '%', ts },
        ],
      });
    const { unmount } = renderWithProviders(<SensorCard sensor={detector(0)} />);
    expect(screen.getByText('Aucune fumée')).toBeInTheDocument();
    expect(screen.getByText('93 %')).toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    unmount();

    // Alarme reçue il y a 30 h : toujours affichée, sans être estompée.
    renderWithProviders(<SensorCard sensor={detector(1, new Date(Date.now() - 30 * 3600_000).toISOString())} />);
    expect(screen.getByRole('alert')).toHaveTextContent('Fumée détectée');
  });

  it('indique une valeur retenue non datée', () => {
    const s = sensor({ readings: sensor().readings.map((r) => ({ ...r, ts_source: 'retained_undated' as const })) });
    renderWithProviders(<SensorCard sensor={s} />);
    expect(screen.getByText(/date réelle inconnue/)).toBeInTheDocument();
  });
});

describe('droits d’accès', () => {
  it('masque les actions d’administration aux lecteurs', () => {
    renderWithProviders(<AdminOnly fallback={<span>lecture seule</span>}>actions admin</AdminOnly>, { role: 'viewer' });
    expect(screen.queryByText('actions admin')).not.toBeInTheDocument();
    expect(screen.getByText('lecture seule')).toBeInTheDocument();
  });

  it('les affiche aux administrateurs', () => {
    renderWithProviders(<AdminOnly>actions admin</AdminOnly>, { role: 'admin' });
    expect(screen.getByText('actions admin')).toBeInTheDocument();
  });
});
