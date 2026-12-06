import { screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { describe, expect, it } from 'vitest';
import { RingGauge } from '@/components/RingGauge';
import { SensorCard, formatTemperatureDelta } from '@/features/sensors/SensorCard';
import { sparkGeometry } from '@/features/sensors/Sparkline';
import { sparkPoints, trendOf, withLatest, type SparkPoint } from '@/features/sensors/sparklines';
import type { ComfortSettings, HistoryResponse } from '@/types/api';
import { renderWithProviders, sensor } from './utils';

const comfort: ComfortSettings = { temperature_min: 19, temperature_max: 23, humidity_min: 40, humidity_max: 60, night_start: '22:00', night_end: '07:00' };

/** Points toutes les 15 min sur `hours` heures, se terminant maintenant. */
function series(hours: number, value: (i: number) => number): SparkPoint[] {
  const now = Date.now();
  const n = hours * 4;
  return Array.from({ length: n + 1 }, (_, i) => ({ t: now - (n - i) * 15 * 60_000, v: value(i) }));
}

describe('mini-courbes', () => {
  it("convertit l'historique de l'API par capteur", () => {
    const history = {
      kind: 'temperature',
      from: '',
      to: '',
      bucket_seconds: 900,
      source: 'raw',
      series: [{ device_id: 'a', unit: '°C', points: [{ ts: '2026-11-21T08:00:00Z', avg: 20.5, min: 20, max: 21, count: 3 }] }],
    } satisfies HistoryResponse;
    expect(sparkPoints(history).get('a')).toEqual([{ t: Date.parse('2026-11-21T08:00:00Z'), v: 20.5 }]);
    expect(sparkPoints(undefined).size).toBe(0);
  });

  it('ajoute la valeur courante seulement si elle est plus récente que le dernier point', () => {
    const points = [{ t: Date.parse('2026-11-21T08:00:00Z'), v: 20 }];
    expect(withLatest(points, { ts: '2026-11-21T08:10:00Z', value: 21 })).toHaveLength(2);
    expect(withLatest(points, { ts: '2026-11-21T07:00:00Z', value: 21 })).toHaveLength(1);
    expect(withLatest(undefined, { ts: '2026-11-21T07:00:00Z', value: 21 })).toEqual([{ t: Date.parse('2026-11-21T07:00:00Z'), v: 21 }]);
  });

  it('place la valeur la plus basse en bas et la plage de confort quand elle est proche', () => {
    const g = sparkGeometry(
      [
        { t: 0, v: 20 },
        { t: 1, v: 22 },
      ],
      { min: 19, max: 23 },
    )!;
    expect(g.last).toEqual({ x: 100, y: expect.any(Number) });
    // 22 est sous le haut de la plage (23) : le dernier point n'est pas tout en haut.
    expect(g.last.y).toBeGreaterThan(3);
    expect(g.band!.h).toBeGreaterThan(0);
    // Plage de confort très éloignée (capteur de congélateur) : ignorée.
    expect(sparkGeometry([{ t: 0, v: -18 }, { t: 1, v: -17 }], { min: 19, max: 23 })!.band).toBeNull();
    expect(sparkGeometry([{ t: 0, v: 20 }])).toBeNull();
  });
});

describe('tendance', () => {
  it("compare la dernière valeur à celle d'il y a une heure", () => {
    expect(trendOf(series(3, (i) => 20 + i * 0.1), 0.3)).toMatchObject({ direction: 'up', delta: expect.closeTo(0.4, 5) });
    expect(trendOf(series(3, (i) => 22 - i * 0.1), 0.3)).toMatchObject({ direction: 'down' });
    expect(trendOf(series(3, () => 21), 0.3)).toMatchObject({ direction: 'flat', delta: 0 });
  });

  it("ne donne pas de tendance sur moins d'une demi-heure d'historique", () => {
    const now = Date.now();
    expect(
      trendOf(
        [
          { t: now - 10 * 60_000, v: 20 },
          { t: now, v: 22 },
        ],
        0.3,
      ),
    ).toBeNull();
    expect(trendOf([], 0.3)).toBeNull();
  });

  it("formate l'écart dans l'unité affichée, sans le décalage des degrés Fahrenheit", () => {
    expect(formatTemperatureDelta(0.6)).toBe('+0,6 °C');
    expect(formatTemperatureDelta(-1)).toBe('−1,0 °C');
    expect(formatTemperatureDelta(1, 'fahrenheit')).toBe('+1,8 °F');
  });
});

describe('carte capteur animée', () => {
  it('affiche la mini-courbe, la tendance et les jauges', () => {
    const history = series(3, (i) => 20 + i * 0.1).slice(0, -1);
    const s = sensor({
      readings: [
        ...sensor().readings.map((r) => (r.kind === 'temperature' ? { ...r, value: 21.2 } : r)),
        { kind: 'battery', value: 15, unit: '%', ts: new Date().toISOString(), ts_source: 'reception', received_at: new Date().toISOString(), binding_id: 'b1', topic: 't' },
      ],
    });
    renderWithProviders(<SensorCard sensor={s} history={history} comfort={comfort} />);
    expect(screen.getByRole('img', { name: /Température des dernières 24 h : de 20,0 °C à 21,2 °C/ })).toBeInTheDocument();
    expect(screen.getByLabelText(/En hausse : \+0,\d °C en 1 h/)).toBeInTheDocument();
    expect(screen.getByRole('img', { name: 'Humidité relative 48 %' })).toBeInTheDocument();
    expect(screen.getByRole('img', { name: 'Batterie 15 %' })).toBeInTheDocument();
    expect(screen.getByText('48 %')).toBeInTheDocument();
    // Le nom de chaque mesure est écrit sous sa jauge, pas seulement dans l'info-bulle.
    expect(screen.getByText('Humidité')).toBeVisible();
    expect(screen.getByText('Batterie')).toBeVisible();
  });

  it('fait glisser la nouvelle valeur dans le sens de la variation et éclaire la carte', async () => {
    const withTemperature = (value: number) => sensor({ readings: sensor().readings.map((r) => (r.kind === 'temperature' ? { ...r, value } : r)) });
    function Live() {
      const [s, setS] = useState(sensor());
      return (
        <>
          <button type="button" onClick={() => setS(withTemperature(22.4))}>
            plus chaud
          </button>
          <button type="button" onClick={() => setS(withTemperature(20.1))}>
            plus froid
          </button>
          <SensorCard sensor={s} />
        </>
      );
    }
    renderWithProviders(<Live />);
    expect(screen.getByText('21,7 °C')).not.toHaveClass('live-roll-up');
    expect(document.querySelector('.live-flash')).toBeNull();
    await userEvent.click(screen.getByRole('button', { name: 'plus chaud' }));
    expect(screen.getByText('22,4 °C')).toHaveClass('live-roll-up');
    expect(document.querySelector('.live-flash')).not.toBeNull();
    await userEvent.click(screen.getByRole('button', { name: 'plus froid' }));
    expect(screen.getByText('20,1 °C')).toHaveClass('live-roll-down');
  });

  it("colore la jauge d'humidité selon la plage de confort", () => {
    renderWithProviders(
      <RingGauge value={72} tone="warning" band={{ min: 40, max: 60 }} label="Humidité relative 72 %">
        72 %
      </RingGauge>,
    );
    const arc = document.querySelector('.ring-gauge-arc')!;
    expect(arc.getAttribute('stroke')).toBe('var(--warning)');
    expect(arc.getAttribute('stroke-dashoffset')).toBe('28');
  });
});
