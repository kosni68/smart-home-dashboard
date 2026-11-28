import { expect, test } from '@playwright/test';
import { pageTitle } from './compte';

/** Ligne de titre d'une tuile de la page Santé : nom puis badge d'état. */
function tileHeader(page: import('@playwright/test').Page, title: string) {
  return page.getByText(title, { exact: true }).first().locator('xpath=..');
}

test('la page Santé voit l’API et la base de données', async ({ page }) => {
  await page.goto('/health');
  await expect(pageTitle(page, 'Santé du système')).toBeVisible();
  for (const tile of ['API Rust', 'PostgreSQL']) {
    await expect(tileHeader(page, tile), tile).toContainText('Opérationnel');
  }
  // Le broker de la configuration initiale est injoignable pendant les tests :
  // la page le signale au lieu de le dire opérationnel.
  await expect(tileHeader(page, 'Broker MQTT')).not.toContainText('Opérationnel');
});
