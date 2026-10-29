import { screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { ConfigTransfer, exportFileName, fileSections, parseConfigFile } from '@/features/settings/ConfigTransfer';
import type { ConfigFile, ConfigImportReport, ConfigImportRequest } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

const file: ConfigFile = {
  format: 'smart-home-dashboard/config',
  version: 1,
  exported_at: '2026-10-29T08:00:00Z',
  app_version: '0.1.0',
  settings: { comfort: { temperature_min: 19 } },
  rooms: [{ id: 'r1', name: 'Salon' }],
  devices: [],
  cameras: [],
};

function report(overrides: Partial<ConfigImportReport> = {}): ConfigImportReport {
  return {
    dry_run: true,
    mode: 'replace',
    exported_at: file.exported_at ?? null,
    app_version: '0.1.0',
    available: ['settings', 'rooms', 'devices', 'cameras'],
    sections: {
      rooms: { created: 0, updated: 1, deleted: 0, deleted_names: [] },
      devices: { created: 0, updated: 0, deleted: 1, deleted_names: ['Capteur garage'] },
      cameras: { created: 0, updated: 0, deleted: 0, deleted_names: [] },
    },
    settings_sections: ['comfort'],
    secrets: 'none',
    warnings: [],
    ...overrides,
  };
}

function jsonFile(content: unknown, name = 'config.json') {
  return new File([JSON.stringify(content)], name, { type: 'application/json' });
}

const body = (init?: RequestInit) => JSON.parse(String(init?.body)) as ConfigImportRequest;

describe('fichier de configuration', () => {
  it('reconnaît uniquement les configurations exportées', () => {
    expect(parseConfigFile(JSON.stringify(file)).version).toBe(1);
    expect(() => parseConfigFile('{pas du json')).toThrow(/JSON/);
    expect(() => parseConfigFile('{"format":"autre"}')).toThrow(/pas une configuration/);
    expect(() => parseConfigFile('[]')).toThrow(/pas une configuration/);
  });

  it('liste les sections présentes et nomme le fichier exporté', () => {
    expect(fileSections(file)).toEqual(['settings', 'rooms', 'devices', 'cameras']);
    expect(exportFileName(new Date(2026, 9, 29, 7, 5, 9))).toBe('smarthome-config-2026-10-29_070509.json');
  });
});

describe('ConfigTransfer', () => {
  it('exporte avec une phrase de passe confirmée', async () => {
    const createObjectURL = vi.fn(() => 'blob:config');
    vi.stubGlobal('URL', Object.assign(URL, { createObjectURL, revokeObjectURL: vi.fn() }));
    const fetch = mockFetch({ 'POST /config/export': file });
    renderWithProviders(<ConfigTransfer />);
    const user = userEvent.setup();

    await user.click(screen.getByRole('switch'));
    const exportButton = screen.getByRole('button', { name: 'Exporter' });
    await user.type(screen.getByLabelText('Phrase de passe'), 'court');
    expect(exportButton).toBeDisabled();
    await user.type(screen.getByLabelText('Phrase de passe'), '-mais-solide');
    await user.type(screen.getByLabelText('Confirmation de la phrase de passe'), 'court-mais-solid');
    expect(screen.getByText('Les deux saisies diffèrent')).toBeInTheDocument();
    await user.type(screen.getByLabelText('Confirmation de la phrase de passe'), 'e');
    expect(exportButton).toBeEnabled();
    await user.click(exportButton);

    await waitFor(() => expect(createObjectURL).toHaveBeenCalled());
    const call = fetch.mock.calls.find(([url]) => String(url).endsWith('/config/export'));
    expect(JSON.parse(String(call?.[1]?.body))).toEqual({ passphrase: 'court-mais-solide' });
    expect(await screen.findByText('Configuration exportée')).toBeInTheDocument();
  });

  it("présente l'aperçu puis importe les sections retenues", async () => {
    const requests: ConfigImportRequest[] = [];
    mockFetch({
      'POST /config/import': (init?: RequestInit) => {
        const req = body(init);
        requests.push(req);
        return report({ dry_run: req.dry_run });
      },
    });
    renderWithProviders(<ConfigTransfer />);
    const user = userEvent.setup();

    await user.upload(screen.getByLabelText('Fichier de configuration'), jsonFile(file));
    expect(await screen.findByText(/Supprimés avec leur historique : Capteur garage/)).toBeInTheDocument();
    expect(requests[0]).toMatchObject({ dry_run: true, mode: 'replace', sections: ['settings', 'rooms', 'devices', 'cameras'] });
    expect(screen.getByText('Confort')).toBeInTheDocument();

    await user.click(screen.getByRole('checkbox', { name: 'Caméras' }));
    await waitFor(() => expect(requests.at(-1)?.sections).toEqual(['settings', 'rooms', 'devices']));
    await user.click(screen.getByRole('radio', { name: /Fusionner/ }));
    await waitFor(() => expect(requests.at(-1)?.mode).toBe('merge'));

    await user.click(await screen.findByRole('button', { name: 'Importer' }));
    expect(await screen.findByText(/dont 1 équipement\(s\) avec leur historique/)).toBeInTheDocument();
    await user.click(screen.getAllByRole('button', { name: 'Importer' }).at(-1)!);

    expect(await screen.findByText('Configuration importée')).toBeInTheDocument();
    expect(requests.at(-1)).toMatchObject({ dry_run: false, mode: 'merge', sections: ['settings', 'rooms', 'devices'] });
    expect(screen.getByText('Import terminé')).toBeInTheDocument();
  });

  it('demande la phrase de passe des mots de passe chiffrés', async () => {
    mockFetch({
      'POST /config/import': (init?: RequestInit) => {
        const req = body(init);
        if (req.passphrase && req.passphrase !== 'la-bonne-phrase') {
          return new Response(
            JSON.stringify({ error: { code: 'validation_error', message: 'certaines valeurs sont invalides', fields: [{ field: 'passphrase', message: 'phrase de passe incorrecte ou fichier modifié' }] } }),
            { status: 422 },
          );
        }
        return report({ secrets: req.passphrase ? 'unlocked' : 'locked' });
      },
    });
    renderWithProviders(<ConfigTransfer />);
    const user = userEvent.setup();

    await user.upload(screen.getByLabelText('Fichier de configuration'), jsonFile({ ...file, secrets: { kdf: 'argon2id-v19-m19456-t2-p1' } }));
    const field = await screen.findByLabelText('Phrase de passe des mots de passe');
    await user.type(field, 'mauvaise-phrase');
    await user.click(screen.getByRole('button', { name: 'Déverrouiller' }));
    expect(await screen.findByText('phrase de passe incorrecte ou fichier modifié')).toBeInTheDocument();

    await user.clear(field);
    await user.type(field, 'la-bonne-phrase');
    await user.click(screen.getByRole('button', { name: 'Déverrouiller' }));
    expect(await screen.findByText(/Mots de passe déchiffrés/)).toBeInTheDocument();
  });

  it('refuse un fichier étranger sans appeler le serveur', async () => {
    const fetch = mockFetch({});
    renderWithProviders(<ConfigTransfer />);
    await userEvent.setup().upload(screen.getByLabelText('Fichier de configuration'), jsonFile({ hello: 'world' }));
    expect(await screen.findByText(/pas une configuration exportée/)).toBeInTheDocument();
    expect(fetch).not.toHaveBeenCalled();
  });
});
