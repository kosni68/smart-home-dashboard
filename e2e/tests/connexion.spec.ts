import { expect, test } from '@playwright/test';
import { ADMIN, login, pageTitle } from './compte';

// Sans la session enregistrée : parcours d'un visiteur non connecté.
test.use({ storageState: { cookies: [], origins: [] } });

test('une page protégée renvoie vers la connexion', async ({ page }) => {
  await page.goto('/temperatures');
  await expect(page).toHaveURL(/\/login$/);
  await expect(page.getByRole('button', { name: 'Se connecter' })).toBeVisible();
});

test('un mauvais mot de passe est refusé', async ({ page }) => {
  await login(page, ADMIN.username, 'mot-de-passe-faux');
  await expect(page.getByRole('alert')).toBeVisible();
  await expect(page).toHaveURL(/\/login$/);
});

test('connexion, retour à la page demandée, puis déconnexion', async ({ page }) => {
  await page.goto('/alerts');
  await expect(page).toHaveURL(/\/login$/);
  await page.getByLabel('Identifiant').fill(ADMIN.username);
  await page.getByLabel('Mot de passe').fill(ADMIN.password);
  await page.getByRole('button', { name: 'Se connecter' }).click();
  await expect(pageTitle(page, 'Alertes et événements')).toBeVisible();

  await page.getByRole('button', { name: 'Se déconnecter' }).click();
  await expect(page).toHaveURL(/\/login$/);
  // La session est bien close côté serveur : une page protégée renvoie à la connexion.
  await page.goto('/');
  await expect(page).toHaveURL(/\/login$/);
});
