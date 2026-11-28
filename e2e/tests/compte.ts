import { expect, type Page } from '@playwright/test';

/** Compte administrateur créé au premier démarrage (ADMIN_* de e2e.env). */
export const ADMIN = {
  username: process.env.E2E_ADMIN_USERNAME ?? 'admin',
  password: process.env.E2E_ADMIN_PASSWORD ?? 'mot-de-passe-admin-de-test',
};

/** Connexion par le formulaire, jusqu'à la vue d'ensemble. */
export async function login(page: Page, username = ADMIN.username, password = ADMIN.password) {
  await page.goto('/login');
  await page.getByLabel('Identifiant').fill(username);
  await page.getByLabel('Mot de passe').fill(password);
  await page.getByRole('button', { name: 'Se connecter' }).click();
}

/** Titre de la page affichée (PageHeader). */
export function pageTitle(page: Page, name: string) {
  return page.getByRole('heading', { level: 1, name, exact: true });
}

/** Erreurs JavaScript non interceptées de la page, à vérifier en fin de test. */
export function collectPageErrors(page: Page) {
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  return {
    expectNone: () => expect(errors, 'erreurs JavaScript de la page').toEqual([]),
  };
}
