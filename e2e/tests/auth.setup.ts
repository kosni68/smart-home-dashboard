import { expect, test as setup } from '@playwright/test';
import { login, pageTitle } from './compte';

// Session administrateur réutilisée par les autres tests (storageState).
setup("connexion de l'administrateur", async ({ page }) => {
  await login(page);
  await expect(pageTitle(page, "Vue d'ensemble")).toBeVisible();
  await page.context().storageState({ path: '.auth/admin.json' });
});
