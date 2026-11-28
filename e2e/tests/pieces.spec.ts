import { expect, test } from '@playwright/test';
import { pageTitle } from './compte';

test('les pièces de la configuration initiale sont présentes', async ({ page }) => {
  await page.goto('/rooms');
  await expect(pageTitle(page, 'Pièces et équipements')).toBeVisible();
  for (const room of ['Salon', 'Chambre des jumeaux', 'Extérieur']) {
    await expect(page.getByRole('button', { name: `Renommer ${room}` })).toBeVisible();
  }
});

test('une pièce se crée, se renomme et se supprime', async ({ page }) => {
  const name = `Atelier e2e ${Date.now()}`;
  const renamed = `${name} bis`;
  await page.goto('/rooms');
  await expect(pageTitle(page, 'Pièces et équipements')).toBeVisible();

  await page.getByRole('button', { name: 'Pièce', exact: true }).click();
  const create = page.getByRole('dialog', { name: 'Nouvelle pièce' });
  await create.getByLabel('Nom').fill(name);
  await create.getByRole('button', { name: 'Enregistrer' }).click();
  await expect(create).toBeHidden();
  await expect(page.getByRole('button', { name: `Renommer ${name}` })).toBeVisible();

  await page.getByRole('button', { name: `Renommer ${name}` }).click();
  const rename = page.getByRole('dialog', { name: 'Renommer la pièce' });
  await rename.getByLabel('Nom').fill(renamed);
  await rename.getByRole('button', { name: 'Enregistrer' }).click();
  await expect(rename).toBeHidden();
  await expect(page.getByRole('button', { name: `Renommer ${renamed}` })).toBeVisible();

  // Après rechargement : la pièce vient bien de la base, pas du cache de la page.
  await page.reload();
  await expect(page.getByRole('button', { name: `Renommer ${renamed}` })).toBeVisible();

  await page.getByRole('button', { name: `Supprimer ${renamed}` }).click();
  const confirm = page.getByRole('alertdialog').or(page.getByRole('dialog', { name: `Supprimer la pièce « ${renamed} » ?` }));
  await confirm.getByRole('button', { name: 'Supprimer' }).click();
  await expect(page.getByRole('button', { name: `Renommer ${renamed}` })).toHaveCount(0);
});
