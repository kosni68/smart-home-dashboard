import {
  Cloud,
  CloudDrizzle,
  CloudFog,
  CloudLightning,
  CloudMoon,
  CloudRain,
  CloudSnow,
  CloudSun,
  Moon,
  Sun,
  type LucideIcon,
} from 'lucide-react';

/** Codes météo WMO (utilisés par Open-Meteo) → libellé et icône. */
export function describeWeather(code: number | null | undefined, isDay = true): { label: string; icon: LucideIcon } {
  if (code === null || code === undefined) return { label: 'Conditions inconnues', icon: Cloud };
  if (code === 0) return { label: 'Ciel dégagé', icon: isDay ? Sun : Moon };
  if (code === 1 || code === 2) return { label: code === 1 ? 'Peu nuageux' : 'Partiellement nuageux', icon: isDay ? CloudSun : CloudMoon };
  if (code === 3) return { label: 'Couvert', icon: Cloud };
  if (code === 45 || code === 48) return { label: 'Brouillard', icon: CloudFog };
  if (code >= 51 && code <= 57) return { label: 'Bruine', icon: CloudDrizzle };
  if ((code >= 61 && code <= 67) || (code >= 80 && code <= 82)) return { label: code >= 80 ? 'Averses' : 'Pluie', icon: CloudRain };
  if ((code >= 71 && code <= 77) || code === 85 || code === 86) return { label: 'Neige', icon: CloudSnow };
  if (code >= 95) return { label: 'Orage', icon: CloudLightning };
  return { label: `Code météo ${code}`, icon: Cloud };
}

/** Famille de conditions d'un code météo WMO (icônes animées, ciel du kiosque). */
export type WeatherKind = 'clear' | 'partly' | 'cloudy' | 'fog' | 'drizzle' | 'rain' | 'snow' | 'storm' | 'unknown';

export function weatherKind(code: number | null | undefined): WeatherKind {
  if (code === null || code === undefined) return 'unknown';
  if (code === 0) return 'clear';
  if (code === 1 || code === 2) return 'partly';
  if (code === 3) return 'cloudy';
  if (code === 45 || code === 48) return 'fog';
  if (code >= 51 && code <= 57) return 'drizzle';
  if ((code >= 61 && code <= 67) || (code >= 80 && code <= 82)) return 'rain';
  if ((code >= 71 && code <= 77) || code === 85 || code === 86) return 'snow';
  if (code >= 95) return 'storm';
  return 'unknown';
}

export function windDirection(deg: number | null | undefined): string {
  if (deg === null || deg === undefined) return '';
  const dirs = ['N', 'NE', 'E', 'SE', 'S', 'SO', 'O', 'NO'];
  return dirs[Math.round(deg / 45) % 8] ?? '';
}
