import { expect, test } from '@playwright/test';
import { collectPageErrors, pageTitle } from './compte';

// Rubriques du menu (AppShell), le babyphone étant masqué par défaut.
const PAGES = [
  'Caméras',
  'Températures',
  'Plan de la maison',
  'Localisation',
  'Pièces et équipements',
  'Volets roulants',
  'Prises et interrupteurs',
  'Garage et portail',
  'Climatisation',
  'Météo',
  'Pollens et allergies',
  'Photovoltaïque et énergie',
  'Scénarios',
  'Alertes et événements',
  'Configuration',
  'Santé du système',
  'Scanner réseau',
  'Explorateur MQTT',
  "Vue d'ensemble",
];

test('chaque rubrique du menu s’affiche sans erreur', async ({ page }) => {
  const errors = collectPageErrors(page);
  await page.goto('/');
  await expect(pageTitle(page, "Vue d'ensemble")).toBeVisible();
  const menu = page.getByRole('navigation', { name: 'Navigation principale' }).filter({ visible: true });
  for (const name of PAGES) {
    await test.step(name, async () => {
      await menu.getByRole('link', { name }).click();
      await expect(pageTitle(page, name)).toBeVisible();
      // Aucune page ne doit tomber sur l'API injoignable.
      await expect(page.getByText('API Rust injoignable')).toHaveCount(0);
    });
  }
  errors.expectNone();
});

test('le mode kiosque s’ouvre', async ({ page }) => {
  const errors = collectPageErrors(page);
  await page.goto('/kiosk');
  await expect(page).toHaveURL(/\/kiosk$/);
  // Horloge du kiosque : heure au format HH:MM.
  await expect(page.getByText(/^\d{1,2}:\d{2}$/).first()).toBeVisible();
  errors.expectNone();
});
