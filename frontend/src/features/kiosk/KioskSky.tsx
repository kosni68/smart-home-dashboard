import { cn } from '@/lib/cn';
import { dayPhase, skyProgress, sunSchedule, useHomePositionVersion, type DayPhase } from '@/lib/sun';
import { weatherKind, type WeatherKind } from '@/lib/weather';

const PHASES: DayPhase[] = ['night', 'dawn', 'day', 'dusk'];
const OVERCAST: WeatherKind[] = ['cloudy', 'fog', 'drizzle', 'rain', 'snow', 'storm'];

/** Hauteur de l'astre (en % de l'écran depuis le haut) sur son arc : bas aux extrémités, haut au milieu. */
export function arcTop(progress: number): number {
  return Math.round((40 - Math.sin(Math.min(1, Math.max(0, progress)) * Math.PI) * 30) * 10) / 10;
}

/**
 * Fond du kiosque : ciel teinté selon l'heure du soleil (aube, jour, crépuscule, nuit,
 * fondus sur deux minutes), astre qui suit son arc, étoiles la nuit, voile gris par
 * temps couvert, pluie, neige ou éclairs selon la météo. Les couleurs sont mêlées au
 * fond du style pour garder le contraste des textes posés dessus. Décoratif.
 */
export function KioskSky({ now, weatherCode }: { now: number; weatherCode: number | null | undefined }) {
  useHomePositionVersion();
  const date = new Date(now);
  const schedule = sunSchedule(date);
  const phase = dayPhase(date, schedule);
  const { night, progress } = skyProgress(date, schedule);
  const kind = weatherKind(weatherCode);
  const overcast = OVERCAST.includes(kind);
  const wet = kind === 'rain' || kind === 'drizzle' || kind === 'storm';
  return (
    <div aria-hidden className="kiosk-sky pointer-events-none fixed inset-0 -z-10 overflow-hidden" data-phase={phase} data-weather={kind}>
      {PHASES.map((p) => (
        <div key={p} className={cn('sky-layer absolute inset-0', `sky-${p}`)} style={{ opacity: p === phase ? 1 : 0 }} />
      ))}
      <div className="sky-stars absolute inset-0" style={{ opacity: overcast ? 0 : phase === 'night' ? 1 : phase === 'day' ? 0 : 0.3 }} />
      <span
        className={cn('sky-body absolute', night ? 'sky-moon' : 'sky-sun')}
        style={{ left: `${Math.round((8 + progress * 84) * 10) / 10}%`, top: `${arcTop(progress)}%`, opacity: overcast ? 0.2 : 1 }}
      />
      {overcast && <div className={cn('sky-overcast absolute inset-0', kind === 'fog' && 'sky-fog')} />}
      {wet && (
        <div className="sky-rain-wrap absolute inset-0">
          <div className={cn('sky-rain absolute inset-x-0', kind === 'drizzle' && 'sky-drizzle')} />
        </div>
      )}
      {kind === 'snow' && (
        <>
          <div className="sky-snow absolute inset-x-0" />
          <div className="sky-snow sky-snow-far absolute inset-x-0" />
        </>
      )}
      {kind === 'storm' && <div className="sky-lightning absolute inset-0" />}
    </div>
  );
}
