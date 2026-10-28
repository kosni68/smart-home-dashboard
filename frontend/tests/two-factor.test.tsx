import { screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { keys } from '@/api/endpoints';
import { TwoFactorCard, groupSecret, svgDataUri } from '@/features/account/TwoFactorCard';
import { LoginPage } from '@/pages/LoginPage';
import { meFor, mockFetch, renderWithProviders } from './utils';

describe('double authentification', () => {
  it('demande le code après le mot de passe puis connecte', async () => {
    const fetch = mockFetch({
      'POST /auth/login': { ...meFor(null), totp_challenge: 'defi-1' },
      'POST /auth/login/totp': (init?: RequestInit) =>
        JSON.parse(String(init?.body)).code === '123456'
          ? meFor('admin')
          : new Response(JSON.stringify({ error: { code: 'validation_error', message: 'x', fields: [{ field: 'code', message: 'code incorrect ou déjà utilisé' }] } }), { status: 422 }),
    });
    const { client } = renderWithProviders(<LoginPage />, { role: null, route: '/login' });
    await userEvent.type(screen.getByLabelText('Identifiant'), 'admin');
    await userEvent.type(screen.getByLabelText('Mot de passe'), 'motdepasse-solide');
    await userEvent.click(screen.getByRole('button', { name: /se connecter/i }));
    const code = await screen.findByLabelText("Code de l'application");
    expect(client.getQueryData(keys.me)).toEqual(meFor(null));
    await userEvent.type(code, '000000');
    await userEvent.click(screen.getByRole('button', { name: /valider/i }));
    expect(await screen.findByText('code incorrect ou déjà utilisé')).toBeInTheDocument();
    await userEvent.clear(code);
    await userEvent.type(code, '123456');
    await userEvent.click(screen.getByRole('button', { name: /valider/i }));
    await waitFor(() => expect(client.getQueryData(keys.me)).toEqual(meFor('admin')));
    const second = fetch.mock.calls.filter(([url]) => String(url).endsWith('/auth/login/totp')).at(-1)!;
    expect(JSON.parse(String(second[1]?.body))).toEqual({ challenge: 'defi-1', code: '123456' });
  });

  it('revient au mot de passe quand le défi a expiré', async () => {
    mockFetch({
      'POST /auth/login': { ...meFor(null), totp_challenge: 'defi-1' },
      'POST /auth/login/totp': new Response(JSON.stringify({ error: { code: 'conflict', message: 'délai dépassé : saisissez de nouveau votre mot de passe', fields: [] } }), { status: 409 }),
    });
    renderWithProviders(<LoginPage />, { role: null, route: '/login' });
    await userEvent.type(screen.getByLabelText('Identifiant'), 'admin');
    await userEvent.type(screen.getByLabelText('Mot de passe'), 'motdepasse-solide');
    await userEvent.click(screen.getByRole('button', { name: /se connecter/i }));
    await userEvent.type(await screen.findByLabelText("Code de l'application"), '123456');
    await userEvent.click(screen.getByRole('button', { name: /valider/i }));
    expect(await screen.findByText(/délai dépassé/)).toBeInTheDocument();
    expect(screen.getByLabelText('Mot de passe')).toBeInTheDocument();
  });

  it('active la double authentification et remet les codes de secours', async () => {
    mockFetch({
      'GET /auth/totp': { enabled: false, recovery_codes_left: 0 },
      'POST /auth/totp/setup': { secret: 'JBSWY3DPEHPK3PXP', otpauth_uri: 'otpauth://totp/x', qr_svg: '<svg xmlns="http://www.w3.org/2000/svg"></svg>' },
      'POST /auth/totp/enable': { recovery_codes: ['abcde-fghjk', 'mnpqr-stuvw'] },
    });
    renderWithProviders(<TwoFactorCard />);
    await userEvent.click(await screen.findByRole('button', { name: /activer/i }));
    await userEvent.type(screen.getByLabelText('Mot de passe actuel'), 'motdepasse-solide');
    await userEvent.click(screen.getByRole('button', { name: 'Continuer' }));
    const qr = await screen.findByRole('img', { name: /QR code/ });
    expect(qr.getAttribute('src')).toMatch(/^data:image\/svg\+xml/);
    expect(screen.getByText('JBSW Y3DP EHPK 3PXP')).toBeInTheDocument();
    await userEvent.type(screen.getByLabelText(/Code affiché/), '123456');
    await userEvent.click(screen.getByRole('button', { name: 'Activer' }));
    expect(await screen.findByText('abcde-fghjk')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Terminer' })).toBeDisabled();
    await userEvent.click(screen.getByLabelText("J'ai conservé ces codes"));
    expect(screen.getByRole('button', { name: 'Terminer' })).toBeEnabled();
  });

  it('formate la clé et le QR code', () => {
    expect(groupSecret('ABCDEFGHIJ')).toBe('ABCD EFGH IJ');
    expect(svgDataUri('<svg/>')).toBe('data:image/svg+xml;charset=utf-8,%3Csvg%2F%3E');
  });
});
