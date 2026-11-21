import { screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { useTheme } from '@/hooks/useTheme';
import { resetHomePosition } from '@/lib/sun';
import { SettingsPage } from '@/pages/SettingsPage';
import { mockFetch, renderWithProviders } from './utils';

const fsModule = 'node:fs';
const { readFileSync } = (await import(/* @vite-ignore */ fsModule)) as { readFileSync: (path: string, encoding: 'utf8') => string };
const themeInit = readFileSync('public/theme-init.js', 'utf8');

function at(hours: number, minutes = 0) {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(new Date(2026, 10, 21, hours, minutes));
}

function Applied() {
  const { style, appliedStyle, nightActive } = useTheme();
  return (
    <p>
      choisi {style} · affiché {appliedStyle} · {nightActive ? 'nuit' : 'jour'}
    </p>
  );
}

afterEach(() => {
  vi.useRealTimers();
  resetHomePosition();
  for (const key of ['shd-night-style', 'shd-style', 'shd-theme', 'shd-sun']) localStorage.removeItem(key);
  delete document.documentElement.dataset.style;
  delete document.documentElement.dataset.theme;
});

describe('style de nuit automatique', () => {
  it("applique le style de nuit en sombre après le coucher du soleil, sans toucher au style choisi", () => {
    at(23);
    localStorage.setItem('shd-style', 'classic');
    localStorage.setItem('shd-theme', 'light');
    localStorage.setItem('shd-night-style', 'space');
    renderWithProviders(<Applied />);
    expect(screen.getByText('choisi classic · affiché space · nuit')).toBeInTheDocument();
    expect(document.documentElement.dataset.style).toBe('space');
    expect(document.documentElement.dataset.theme).toBe('dark');
  });

  it('garde le style du jour en journée', () => {
    at(12);
    localStorage.setItem('shd-theme', 'light');
    localStorage.setItem('shd-night-style', 'space');
    renderWithProviders(<Applied />);
    expect(screen.getByText('choisi classic · affiché classic · jour')).toBeInTheDocument();
    expect(document.documentElement.dataset.theme).toBe('light');
  });

  it('passe le même style en sombre la nuit', () => {
    at(5);
    localStorage.setItem('shd-style', 'nordic');
    localStorage.setItem('shd-theme', 'light');
    localStorage.setItem('shd-night-style', 'same');
    renderWithProviders(<Applied />);
    expect(document.documentElement.dataset.style).toBe('nordic');
    expect(document.documentElement.dataset.theme).toBe('dark');
  });

  it('suit les heures du soleil gardées pour la position de la maison', () => {
    // 18 h en novembre : nuit à Paris (coucher vers 17 h), alors que la valeur par défaut serait 20 h.
    at(18);
    localStorage.setItem('shd-sun', JSON.stringify({ latitude: 48.8566, longitude: 2.3522, rise: 485, set: 1022 }));
    localStorage.setItem('shd-night-style', 'same');
    new Function(themeInit)();
    expect(document.documentElement.dataset.theme).toBe('dark');
  });

  it("l'applique avant le premier rendu, comme le style choisi", () => {
    at(22);
    localStorage.setItem('shd-style', 'classic');
    localStorage.setItem('shd-theme', 'light');
    localStorage.setItem('shd-night-style', 'volcano');
    new Function(themeInit)();
    expect(document.documentElement.dataset.style).toBe('volcano');
    expect(document.documentElement.dataset.theme).toBe('dark');
    at(9);
    new Function(themeInit)();
    expect(document.documentElement.dataset.style).toBe('classic');
    expect(document.documentElement.dataset.theme).toBe('light');
  });

  it("se choisit dans la carte Thème et s'enregistre sur l'appareil", async () => {
    at(12);
    mockFetch({});
    renderWithProviders(<SettingsPage />, { role: 'viewer' });
    const select = screen.getByLabelText('La nuit');
    expect(select).toHaveValue('off');
    expect(screen.getByText(/Position de la maison inconnue/)).toBeInTheDocument();
    await userEvent.selectOptions(select, 'same');
    expect(localStorage.getItem('shd-night-style')).toBe('same');
    await userEvent.selectOptions(select, 'space');
    expect(localStorage.getItem('shd-night-style')).toBe('space');
  });
});
