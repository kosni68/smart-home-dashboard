import { defineConfig, devices } from '@playwright/test';

const browser = {
  ...devices['Desktop Chrome'],
  ...(process.env.E2E_CHANNEL ? { channel: process.env.E2E_CHANNEL } : {}),
};

/**
 * Tests de bout en bout contre la stack Docker (npm run stack:up).
 * E2E_BASE_URL : adresse du tableau de bord (port HTTP_PORT de e2e.env).
 * E2E_CHANNEL : navigateur installé à utiliser (« chrome », « msedge ») au lieu
 * du Chromium de Playwright, pratique en local.
 */
export default defineConfig({
  testDir: './tests',
  // Une seule base partagée : les tests s'exécutent l'un après l'autre.
  workers: 1,
  fullyParallel: false,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  timeout: 30_000,
  expect: { timeout: 10_000 },
  reporter: process.env.CI ? [['list'], ['html', { open: 'never' }]] : 'list',
  use: {
    baseURL: process.env.E2E_BASE_URL ?? 'http://127.0.0.1:18080',
    locale: 'fr-FR',
    timezoneId: 'Europe/Paris',
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
  },
  projects: [
    { name: 'connexion', testMatch: /auth\.setup\.ts/, use: browser },
    {
      name: 'chromium',
      dependencies: ['connexion'],
      use: { ...browser, storageState: '.auth/admin.json' },
    },
  ],
});
