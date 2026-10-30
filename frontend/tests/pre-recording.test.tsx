import { screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { CameraSettings } from '@/features/settings/CameraSettings';
import { mockFetch, renderWithProviders } from './utils';

const cameras = {
  layout: 'auto',
  max_simultaneous_streams: 4,
  recording_enabled: true,
  recording_retention_days: 7,
  recording_default_seconds: 60,
  pre_record_seconds: 0,
  detection_snapshots: true,
};

describe('pré-enregistrement', () => {
  it('règle les secondes conservées avant chaque événement', async () => {
    let saved: unknown = null;
    mockFetch({
      '/settings': { cameras, meta: { gateway_enabled: true } },
      '/cameras': [],
      'PUT /settings/cameras': (init?: RequestInit) => {
        saved = JSON.parse(String(init?.body));
        return saved;
      },
    });
    renderWithProviders(<CameraSettings />);
    const field = await screen.findByLabelText('Pré-enregistrement (secondes, 0 = désactivé)');
    expect(field).toHaveValue(0);
    expect(screen.getByText(/connectée en permanence/)).toBeInTheDocument();
    await userEvent.clear(field);
    await userEvent.type(field, '10');
    await userEvent.click(screen.getByRole('button', { name: 'Enregistrer' }));
    await waitFor(() => expect(saved).toMatchObject({ recording_enabled: true, pre_record_seconds: 10 }));
  });
});
