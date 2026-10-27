import { describe, expect, it } from 'vitest';
import { formatAgo, formatEnergy, formatPower, formatReading, formatTemperature, freshnessOf, liveHealth } from '@/lib/format';

describe('formatage', () => {
  it('distingue puissance et énergie', () => {
    expect(formatPower(850)).toBe('850 W');
    expect(formatPower(2500)).toMatch(/^2,50\s?kW$/);
    expect(formatEnergy(950)).toBe('950 Wh');
    expect(formatEnergy(12_345)).toMatch(/^12,35\s?kWh$/);
    expect(formatPower(null)).toBe('—');
  });

  it('formate les températures dans l’unité choisie', () => {
    expect(formatTemperature(21.66)).toBe('21,7 °C');
    expect(formatTemperature(20, 'fahrenheit')).toBe('68,0 °F');
    expect(formatTemperature(undefined)).toBe('—');
    expect(formatReading({ kind: 'humidity', value: 48.4, unit: '%' })).toBe('48 %');
  });

  it('exprime les durées relatives', () => {
    const now = Date.parse('2026-10-27T12:00:00Z');
    expect(formatAgo('2026-10-27T11:59:58Z', now)).toBe("à l'instant");
    expect(formatAgo('2026-10-27T11:55:00Z', now)).toBe('il y a 5 min');
    expect(formatAgo('2026-10-27T09:00:00Z', now)).toBe('il y a 3 h');
    expect(formatAgo(null, now)).toBe('jamais');
  });
});

describe('fraîcheur des données', () => {
  const now = Date.parse('2026-10-27T12:00:00Z');
  it('respecte les seuils configurés', () => {
    expect(freshnessOf('2026-10-27T11:30:00Z', 'reception', now, 3600, 10800)).toBe('fresh');
    expect(freshnessOf('2026-10-27T10:00:00Z', 'reception', now, 3600, 10800)).toBe('stale');
    expect(freshnessOf('2026-10-27T08:00:00Z', 'payload', now, 3600, 10800)).toBe('offline');
    expect(freshnessOf(null, undefined, now, 3600, 10800)).toBe('no_data');
    expect(freshnessOf('2026-10-27T11:59:00Z', 'retained_undated', now, 3600, 10800)).toBe('undated');
  });

  it('combine état serveur et fraîcheur locale', () => {
    expect(liveHealth('ok', 'offline')).toBe('offline');
    expect(liveHealth('invalid', 'fresh')).toBe('invalid');
    expect(liveHealth('disabled', 'fresh')).toBe('disabled');
    expect(liveHealth('stale', 'fresh')).toBe('ok');
  });
});
