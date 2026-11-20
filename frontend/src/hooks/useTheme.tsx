import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from 'react';
import { onDevicePrefsApplied, readPref, writePref } from '@/features/personalization/devicePrefs';

export type ThemePreference = 'system' | 'light' | 'dark';
const STORAGE_KEY = 'shd-theme';

export type ThemeStyle =
  | 'classic'
  | 'geek'
  | 'futuristic'
  | 'military'
  | 'space'
  | 'cyberpunk'
  | 'steampunk'
  | 'brutal'
  | 'glass'
  | 'synthwave'
  | 'pixel'
  | 'nature'
  | 'sketch'
  | 'contrast'
  | 'ocean'
  | 'artdeco'
  | 'newspaper'
  | 'bauhaus'
  | 'zen'
  | 'seventies'
  | 'blueprint'
  | 'candy'
  | 'volcano'
  | 'comic';
const STYLE_KEY = 'shd-style';

/** Styles d'affichage, définis dans styles/index.css. `scheme` : mode imposé par le style. */
export const themeStyles: readonly { id: ThemeStyle; label: string; description: string; scheme?: 'dark' }[] = [
  { id: 'classic', label: 'Classique', description: 'Sobre et lisible, en clair ou en sombre.' },
  { id: 'geek', label: 'Geek', description: 'Terminal à phosphore vert, police à chasse fixe.', scheme: 'dark' },
  { id: 'futuristic', label: 'Futuriste', description: 'Interface tête haute, néons cyan et grille.', scheme: 'dark' },
  { id: 'military', label: 'Militaire', description: 'Kaki, pochoir et relevés tactiques.' },
  { id: 'space', label: 'Spatial', description: 'Ciel étoilé et halo de nébuleuse.', scheme: 'dark' },
  { id: 'cyberpunk', label: 'Cyberpunk', description: 'Jaune électrique, glitch et coins biseautés.', scheme: 'dark' },
  { id: 'steampunk', label: 'Steampunk', description: 'Laiton, parchemin et cadres gravés.' },
  { id: 'brutal', label: 'Néo-brutal', description: 'Aplats vifs, bordures épaisses et ombres franches.' },
  { id: 'glass', label: 'Verre', description: 'Aurore boréale derrière des panneaux dépolis.', scheme: 'dark' },
  { id: 'synthwave', label: 'Synthwave', description: 'Soleil couchant néon, magenta et violet.', scheme: 'dark' },
  { id: 'pixel', label: 'Pixel', description: 'Police 8 bits, cadres crénelés et étoiles carrées.', scheme: 'dark' },
  { id: 'nature', label: 'Nature', description: 'Sauge, lin et cartes en forme de feuille.' },
  { id: 'sketch', label: 'Croquis', description: 'Cahier quadrillé ou ardoise, trait à main levée.' },
  { id: 'contrast', label: 'Contraste élevé', description: 'Noir et blanc francs, police très lisible.' },
  { id: 'ocean', label: 'Océan', description: 'Lagon turquoise ou abysses, vagues en bas de page.' },
  { id: 'artdeco', label: 'Art déco', description: 'Noir et or, coins rentrants et éventails.', scheme: 'dark' },
  { id: 'newspaper', label: 'Journal', description: 'Papier journal, double filet et titre gothique.' },
  { id: 'bauhaus', label: 'Bauhaus', description: 'Couleurs primaires, formes géométriques, titres en minuscules.' },
  { id: 'zen', label: 'Zen', description: 'Papier washi, encre et sceau vermillon.' },
  { id: 'seventies', label: 'Années 70', description: 'Orange, moutarde et brun, bandes rétro.' },
  { id: 'blueprint', label: "Plan d'architecte", description: 'Bleu de tirage, quadrillage et cotes au crayon.', scheme: 'dark' },
  { id: 'candy', label: 'Bonbon', description: 'Pastels, formes rondes et confettis.' },
  { id: 'volcano', label: 'Volcan', description: 'Basalte, braises et lueur de lave.', scheme: 'dark' },
  { id: 'comic', label: 'Bande dessinée', description: 'Cases cernées, lettrage BD et trame en points.' },
];

function readPreference(): ThemePreference {
  const v = readPref(STORAGE_KEY);
  return v === 'light' || v === 'dark' ? v : 'system';
}

function readStyle(): ThemeStyle {
  const v = readPref(STYLE_KEY);
  return themeStyles.find((s) => s.id === v)?.id ?? 'classic';
}

function systemDark(): boolean {
  return typeof window !== 'undefined' && typeof window.matchMedia === 'function' && window.matchMedia('(prefers-color-scheme: dark)').matches;
}

interface ThemeContextValue {
  preference: ThemePreference;
  resolved: 'light' | 'dark';
  setPreference: (p: ThemePreference) => void;
  style: ThemeStyle;
  setStyle: (s: ThemeStyle) => void;
  /** Mode imposé par le style courant (la préférence est alors conservée pour les autres styles). */
  lockedScheme: 'dark' | null;
  /** Mode issu de la préférence seule, appliqué aux styles qui n'imposent rien. */
  preferredScheme: 'light' | 'dark';
}

const ThemeContext = createContext<ThemeContextValue | null>(null);

export function ThemeProvider({ children }: { children: ReactNode }) {
  const [preference, setPref] = useState<ThemePreference>(readPreference);
  const [style, setStyleState] = useState<ThemeStyle>(readStyle);
  const [osDark, setOsDark] = useState<boolean>(systemDark);

  useEffect(() => {
    if (typeof window.matchMedia !== 'function') return;
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const onChange = () => setOsDark(mq.matches);
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  }, []);

  // Personnalisation de l'appareil restaurée depuis le serveur ou copiée d'un autre appareil.
  useEffect(
    () =>
      onDevicePrefsApplied(() => {
        setPref(readPreference());
        setStyleState(readStyle());
      }),
    [],
  );

  const lockedScheme = themeStyles.find((s) => s.id === style)?.scheme ?? null;
  const preferredScheme: 'light' | 'dark' = preference === 'system' ? (osDark ? 'dark' : 'light') : preference;
  const resolved = lockedScheme ?? preferredScheme;

  useEffect(() => {
    document.documentElement.dataset.theme = resolved;
    document.documentElement.dataset.style = style;
  }, [resolved, style]);

  const setPreference = useCallback((p: ThemePreference) => {
    setPref(p);
    writePref(STORAGE_KEY, p);
  }, []);

  const setStyle = useCallback((s: ThemeStyle) => {
    setStyleState(s);
    writePref(STYLE_KEY, s);
  }, []);

  const value = useMemo(
    () => ({ preference, resolved, setPreference, style, setStyle, lockedScheme, preferredScheme }),
    [preference, resolved, setPreference, style, setStyle, lockedScheme, preferredScheme],
  );
  return <ThemeContext.Provider value={value}>{children}</ThemeContext.Provider>;
}

export function useTheme(): ThemeContextValue {
  const ctx = useContext(ThemeContext);
  if (!ctx) throw new Error('useTheme doit être utilisé dans <ThemeProvider>');
  return ctx;
}
