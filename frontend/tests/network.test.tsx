import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { NetworkPage } from '@/pages/NetworkPage';
import type { NetworkScan, NetworkScanResponse, ScannedHost } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

const now = new Date().toISOString();

function host(overrides: Partial<ScannedHost> = {}): ScannedHost {
  return {
    ip: '192.168.1.196',
    hostname: 'camera-entree.home',
    latency_ms: 2.4,
    open_ports: [
      { port: 80, service: 'HTTP' },
      { port: 554, service: 'RTSP' },
    ],
    http_title: 'IPC Web',
    http_server: null,
    hint: 'Caméra ou enregistreur',
    known: 'Caméra « Entrée »',
    ...overrides,
  };
}

function scan(overrides: Partial<NetworkScan> = {}): NetworkScan {
  return { target: '192.168.1.0/24', state: 'done', started_at: now, finished_at: now, total: 254, scanned: 254, ping: true, hosts: [], ...overrides };
}

function response(overrides: Partial<NetworkScanResponse> = {}): NetworkScanResponse {
  return {
    scan: null,
    suggestions: ['192.168.1.0/24'],
    allowed_networks: ['192.168.1.0/24'],
    max_hosts: 1024,
    ports: [{ port: 80, service: 'HTTP' }],
    ...overrides,
  };
}

describe('scanner réseau', () => {
  it('est réservé aux administrateurs', () => {
    mockFetch({});
    renderWithProviders(<NetworkPage />, { role: 'viewer' });
    expect(screen.getByText(/réservée aux administrateurs/)).toBeInTheDocument();
  });

  it('lance un scan sur le réseau suggéré et affiche la progression', async () => {
    let state = response();
    let posted: unknown = null;
    mockFetch({
      'GET /network/scan': () => state,
      'POST /network/scan': (init?: RequestInit) => {
        posted = JSON.parse(String(init?.body));
        const running = scan({ state: 'running', finished_at: null, scanned: 64, hosts: [host()] });
        state = response({ scan: running });
        return running;
      },
    });
    renderWithProviders(<NetworkPage />);
    expect(await screen.findByText('Aucun scan lancé')).toBeInTheDocument();
    expect(screen.getByLabelText('Adresses à analyser')).toHaveValue('192.168.1.0/24');

    await userEvent.click(screen.getByRole('button', { name: /Scanner/ }));
    await waitFor(() => expect(posted).toEqual({ target: '192.168.1.0/24' }));
    expect(await screen.findByText('64 / 254 adresses')).toBeInTheDocument();
    expect(screen.getByRole('progressbar', { name: 'Progression du scan' })).toHaveAttribute('aria-valuenow', '64');
    expect(screen.getByRole('button', { name: /Arrêter/ })).toBeInTheDocument();
    expect(screen.getByLabelText('Adresses à analyser')).toBeDisabled();
  });

  it('affiche les appareils trouvés, leurs services et filtre la liste', async () => {
    mockFetch({
      'GET /network/scan': response({
        scan: scan({
          hosts: [
            host(),
            host({
              ip: '192.168.1.254',
              hostname: null,
              http_title: 'Freebox OS',
              http_server: 'nginx',
              hint: 'Box ou routeur',
              known: null,
              open_ports: [{ port: 443, service: 'HTTPS' }],
              latency_ms: 12.6,
            }),
          ],
        }),
      }),
    });
    renderWithProviders(<NetworkPage />);
    expect(await screen.findByText('2 appareils actifs sur')).toBeInTheDocument();

    const camera = screen.getByText('192.168.1.196').closest('li')!;
    expect(within(camera).getByText('Caméra « Entrée »')).toBeInTheDocument();
    expect(within(camera).getByText('camera-entree.home')).toBeInTheDocument();
    expect(within(camera).getByText('IPC Web')).toBeInTheDocument();
    expect(within(camera).getByText('RTSP')).toBeInTheDocument();
    expect(within(camera).getByText('2,4 ms')).toBeInTheDocument();
    expect(within(camera).getByRole('link', { name: /Ouvrir/ })).toHaveAttribute('href', 'http://192.168.1.196/');

    const box = screen.getByText('192.168.1.254').closest('li')!;
    expect(within(box).getByText('Freebox OS')).toBeInTheDocument();
    expect(within(box).getByText('Serveur web : nginx')).toBeInTheDocument();
    expect(within(box).getByText('13 ms')).toBeInTheDocument();
    expect(within(box).getByRole('link', { name: /Ouvrir/ })).toHaveAttribute('href', 'https://192.168.1.254/');

    await userEvent.type(screen.getByLabelText('Filtrer les appareils'), 'rtsp');
    expect(screen.getByText('192.168.1.196')).toBeInTheDocument();
    expect(screen.queryByText('192.168.1.254')).not.toBeInTheDocument();
    expect(screen.queryByText(/Ping indisponible/)).not.toBeInTheDocument();
  });

  it('prévient quand le ping est indisponible et liste les appareils sans port ouvert', async () => {
    mockFetch({
      'GET /network/scan': response({
        scan: scan({ ping: false, hosts: [host({ ip: '192.168.1.180', hostname: null, http_title: null, hint: null, known: null, open_ports: [] })] }),
      }),
    });
    renderWithProviders(<NetworkPage />);
    expect(await screen.findByText(/Ping indisponible sur ce serveur/)).toBeInTheDocument();
    const phone = screen.getByText('192.168.1.180').closest('li')!;
    expect(within(phone).getByText('Aucun port ouvert parmi ceux testés')).toBeInTheDocument();
    expect(within(phone).queryByRole('link', { name: /Ouvrir/ })).not.toBeInTheDocument();
  });

  it('signale une plage refusée sous le champ', async () => {
    mockFetch({
      'GET /network/scan': response({ suggestions: [] }),
      'POST /network/scan': new Response(
        JSON.stringify({
          error: {
            code: 'validation_error',
            message: 'certaines valeurs sont invalides',
            fields: [{ field: 'target', message: "l'adresse 8.8.8.8 n'appartient à aucun réseau autorisé (variable ALLOWED_NETWORKS)" }],
          },
        }),
        { status: 422 },
      ),
    });
    renderWithProviders(<NetworkPage />);
    const input = await screen.findByLabelText('Adresses à analyser');
    await userEvent.type(input, '8.8.8.8');
    await userEvent.click(screen.getByRole('button', { name: /Scanner/ }));
    expect(await screen.findByRole('alert')).toHaveTextContent("n'appartient à aucun réseau autorisé");
    expect(input).toHaveAttribute('aria-invalid', 'true');
  });
});
