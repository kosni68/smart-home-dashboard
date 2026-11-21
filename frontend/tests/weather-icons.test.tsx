import { render } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { WeatherIcon } from '@/components/WeatherIcon';
import { weatherKind } from '@/lib/weather';

describe('icônes météo animées', () => {
  it('classe les codes WMO par famille de conditions', () => {
    expect([0, 1, 2, 3, 45, 51, 61, 80, 71, 86, 95, 99, null, 4].map(weatherKind)).toEqual([
      'clear',
      'partly',
      'partly',
      'cloudy',
      'fog',
      'drizzle',
      'rain',
      'rain',
      'snow',
      'snow',
      'storm',
      'storm',
      'unknown',
      'unknown',
    ]);
  });

  it('dessine le soleil le jour, la lune la nuit', () => {
    const { container, rerender } = render(<WeatherIcon code={0} />);
    expect(container.querySelector('.wx-rays')).not.toBeNull();
    rerender(<WeatherIcon code={0} isDay={false} />);
    expect(container.querySelector('.wx-rays')).toBeNull();
    expect(container.querySelector('.wx-moon')).not.toBeNull();
  });

  it('fait tomber la pluie et la neige, et peut rester fixe', () => {
    const { container, rerender } = render(<WeatherIcon code={63} />);
    const svg = container.querySelector('svg')!;
    expect(svg).toHaveAttribute('data-kind', 'rain');
    expect(svg).toHaveClass('wx-animated');
    expect(svg).toHaveAttribute('aria-hidden', 'true');
    expect(container.querySelectorAll('.wx-drop')).toHaveLength(3);
    rerender(<WeatherIcon code={73} animated={false} />);
    expect(container.querySelectorAll('.wx-flake')).toHaveLength(3);
    expect(container.querySelector('svg')).not.toHaveClass('wx-animated');
  });

  it("ne pose jamais l'animation sur un élément déjà placé par un attribut transform", () => {
    for (const code of [0, 2, 3, 45, 53, 63, 73, 95]) {
      for (const isDay of [true, false]) {
        const { container, unmount } = render(<WeatherIcon code={code} isDay={isDay} />);
        for (const el of container.querySelectorAll('[class*="wx-"]')) {
          if (el.tagName.toLowerCase() === 'svg') continue;
          expect(el.hasAttribute('transform'), `${code} ${el.getAttribute('class')}`).toBe(false);
        }
        unmount();
      }
    }
  });
});
