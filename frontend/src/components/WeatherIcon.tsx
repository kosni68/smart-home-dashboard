import type { ReactNode } from 'react';
import { cn } from '@/lib/cn';
import { weatherKind } from '@/lib/weather';

/** Nuage (trait des icônes Lucide, grille de 24). */
const CLOUD = 'M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z';
const RAYS = [0, 45, 90, 135, 180, 225, 270, 315];

function Sun({ cx, cy, r, ray }: { cx: number; cy: number; r: number; ray: [number, number] }) {
  return (
    <g className="wx-sun" style={{ transformOrigin: `${cx}px ${cy}px` }}>
      <circle cx={cx} cy={cy} r={r} fill="color-mix(in oklab, var(--warning) 35%, transparent)" stroke="var(--warning)" />
      <g className="wx-rays" style={{ transformOrigin: `${cx}px ${cy}px` }} stroke="var(--warning)">
        {RAYS.map((deg) => {
          const a = (deg * Math.PI) / 180;
          return (
            <line
              key={deg}
              x1={(cx + Math.cos(a) * ray[0]).toFixed(2)}
              y1={(cy + Math.sin(a) * ray[0]).toFixed(2)}
              x2={(cx + Math.cos(a) * ray[1]).toFixed(2)}
              y2={(cy + Math.sin(a) * ray[1]).toFixed(2)}
            />
          );
        })}
      </g>
    </g>
  );
}

/**
 * Placement par l'attribut `transform` du groupe, animation (propriété CSS transform)
 * sur l'élément intérieur : la seconde remplacerait le premier sur un même élément.
 */
function Place({ at, children }: { at: string; children: ReactNode }) {
  return <g transform={at}>{children}</g>;
}

function Moon({ small = false }: { small?: boolean }) {
  const moon = (
    <g className="wx-moon">
      <path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z" fill="color-mix(in oklab, var(--warning) 22%, transparent)" stroke="currentColor" />
      {!small && (
        <>
          <path className="wx-star" d="M19 3v2M18 4h2" stroke="currentColor" strokeWidth="1.5" />
          <path className="wx-star wx-star-2" d="M21.5 8v1.6M20.7 8.8h1.6" stroke="currentColor" strokeWidth="1.25" />
        </>
      )}
    </g>
  );
  return small ? <Place at="translate(-1.5 -1.5) scale(0.62)">{moon}</Place> : moon;
}

function Cloud({ at, back = false }: { at?: string; back?: boolean }) {
  const path = back ? (
    <path className="wx-cloud-back" d={CLOUD} stroke="currentColor" strokeOpacity="0.55" />
  ) : (
    <path className="wx-cloud" d={CLOUD} fill="var(--wx-cloud-fill, var(--surface))" stroke="currentColor" />
  );
  return at ? <Place at={at}>{path}</Place> : path;
}

/** Nuage remonté pour laisser la place à la pluie, à la neige ou à l'éclair. */
function HighCloud() {
  return <Cloud at="translate(0 -4.5)" />;
}

function Drops({ length, className }: { length: number; className: string }) {
  return (
    <g stroke="var(--accent)" className={className}>
      {[8, 12, 16].map((x, i) => (
        <line key={x} className={`wx-drop wx-delay-${i}`} x1={x} y1={16.5 + (i % 2)} x2={x - 0.6} y2={16.5 + (i % 2) + length} />
      ))}
    </g>
  );
}

/**
 * Icône météo dessinée (codes WMO d'Open-Meteo), au trait des icônes de l'interface :
 * soleil qui tourne lentement, lune qui flotte, nuages qui glissent, pluie et neige qui
 * tombent, éclair qui clignote. `animated={false}` : icône fixe (tableaux, listes).
 * Décorative : le libellé des conditions est toujours écrit à côté.
 */
export function WeatherIcon({ code, isDay = true, animated = true, className }: { code: number | null | undefined; isDay?: boolean; animated?: boolean; className?: string }) {
  const kind = weatherKind(code);
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      className={cn('weather-icon shrink-0 overflow-visible', animated && 'wx-animated', className)}
      data-kind={kind}
      aria-hidden
    >
      {kind === 'clear' && (isDay ? <Sun cx={12} cy={12} r={4.2} ray={[7, 9.6]} /> : <Moon />)}
      {kind === 'partly' && (
        <>
          {isDay ? <Sun cx={8.5} cy={8.5} r={3} ray={[5, 6.8]} /> : <Moon small />}
          <Cloud at="translate(4 4.2) scale(0.82)" />
        </>
      )}
      {kind === 'cloudy' && (
        <>
          <Cloud at="translate(-2.5 -3) scale(0.62)" back />
          <Cloud />
        </>
      )}
      {kind === 'fog' && (
        <>
          <HighCloud />
          <g className="wx-fog" strokeOpacity="0.8">
            <path d="M5 17.5h12" />
            <path className="wx-fog-2" d="M8 20.5h12" />
            <path d="M4 23.5h10" />
          </g>
        </>
      )}
      {kind === 'drizzle' && (
        <>
          <HighCloud />
          <Drops length={1.4} className="wx-drizzle" />
        </>
      )}
      {kind === 'rain' && (
        <>
          <HighCloud />
          <Drops length={3} className="wx-rain" />
        </>
      )}
      {kind === 'snow' && (
        <>
          <HighCloud />
          <g fill="currentColor" stroke="none">
            {[8, 12, 16].map((x, i) => (
              <circle key={x} className={`wx-flake wx-delay-${i}`} cx={x} cy={18 + (i % 2) * 1.5} r="1.1" />
            ))}
          </g>
        </>
      )}
      {kind === 'storm' && (
        <>
          <HighCloud />
          <path className="wx-bolt" d="m13 13.5-3.2 4.6h4l-3 4.4" stroke="var(--warning)" strokeWidth="2.2" />
        </>
      )}
      {kind === 'unknown' && <path d={CLOUD} stroke="currentColor" strokeOpacity="0.7" strokeDasharray="2 3" />}
    </svg>
  );
}
