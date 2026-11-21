import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { onDevicePrefsApplied, readPref, writePref } from '@/features/personalization/devicePrefs';
import { notifyMotionChange, withViewTransition } from '@/lib/motion';
import { isNightAt, useHomePositionVersion } from '@/lib/sun';

export type ThemePreference = 'system' | 'light' | 'dark';
const STORAGE_KEY = 'shd-theme';

export type ThemeStyle =
  | 'classic'
  | 'modern'
  | 'cupertino'
  | 'habitacle'
  | 'nordic'
  | 'glass'
  | 'contrast'
  | 'prestige'
  | 'couture'
  | 'artdeco'
  | 'newspaper'
  | 'zen'
  | 'geek'
  | 'amber'
  | 'bios'
  | 'code'
  | 'circuit'
  | 'blueprint'
  | 'futuristic'
  | 'cyberpunk'
  | 'pixel'
  | 'steampunk'
  | 'bauhaus'
  | 'seventies'
  | 'synthwave'
  | 'military'
  | 'nature'
  | 'ocean'
  | 'space'
  | 'volcano'
  | 'brutal'
  | 'sketch'
  | 'candy'
  | 'comic';
const STYLE_KEY = 'shd-style';

/**
 * Animations de l'interface sur cet appareil : selon le système (prefers-reduced-motion,
 * soit « Afficher les animations dans Windows » ou « Réduire les animations » du téléphone),
 * toujours (même si le système les réduit) ou réduites.
 */
export type MotionPreference = 'system' | 'full' | 'reduced';
const MOTION_KEY = 'shd-motion';

export type ThemeCategory = 'essentials' | 'elegance' | 'tech' | 'retro' | 'nature' | 'playful';

/** Catégories du choix de style, dans l'ordre d'affichage. */
export const themeCategories: readonly { id: ThemeCategory; label: string; description: string }[] = [
  { id: 'essentials', label: 'Essentiels', description: 'Sobres et modernes, pour tous les jours.' },
  { id: 'elegance', label: 'Élégance', description: 'Classe et raffinés, typographie soignée.' },
  { id: 'tech', label: 'Informatique et geek', description: 'Terminaux, code, circuits et science-fiction.' },
  { id: 'retro', label: 'Rétro', description: 'Vapeur, Bauhaus, années 70 et 80.' },
  { id: 'nature', label: 'Nature et cosmos', description: 'Végétal, mer, ciel étoilé et volcan.' },
  { id: 'playful', label: 'Ludiques', description: 'Dessin, bande dessinée et couleurs vives.' },
];

/** Styles d'affichage, définis dans styles/index.css, rangés par catégorie. `scheme` : mode imposé par le style. */
export const themeStyles: readonly { id: ThemeStyle; label: string; description: string; category: ThemeCategory; scheme?: 'dark' }[] = [
  { id: 'classic', category: 'essentials', label: 'Classique', description: 'Sobre et lisible, en clair ou en sombre.' },
  { id: 'modern', category: 'essentials', label: 'Moderne', description: 'Police Inter, ombres douces et accent indigo.' },
  { id: 'cupertino', category: 'essentials', label: 'Cupertino', description: 'Épuré façon Apple : gris clair, bleu système, grands arrondis.' },
  { id: 'habitacle', category: 'essentials', label: 'Habitacle', description: 'Écran de voiture électrique façon Tesla, route en fond.' },
  { id: 'nordic', category: 'essentials', label: 'Nordique', description: 'Bleus glacier et montagnes, en neige ou nuit polaire.' },
  { id: 'glass', category: 'essentials', label: 'Verre', description: 'Aurore boréale derrière des panneaux dépolis.', scheme: 'dark' },
  { id: 'contrast', category: 'essentials', label: 'Contraste élevé', description: 'Noir et blanc francs, police très lisible.' },
  { id: 'prestige', category: 'elegance', label: 'Prestige', description: 'Ivoire et bordeaux ou marine et champagne, capitales fines.' },
  { id: 'couture', category: 'elegance', label: 'Couture', description: 'Magazine de mode : noir et blanc, titres Didot.' },
  { id: 'artdeco', category: 'elegance', label: 'Art déco', description: 'Noir et or, coins rentrants et éventails.', scheme: 'dark' },
  { id: 'newspaper', category: 'elegance', label: 'Journal', description: 'Papier journal, double filet et titre gothique.' },
  { id: 'zen', category: 'elegance', label: 'Zen', description: 'Papier washi, encre et sceau vermillon.' },
  { id: 'geek', category: 'tech', label: 'Geek', description: 'Terminal à phosphore vert, police à chasse fixe.', scheme: 'dark' },
  { id: 'amber', category: 'tech', label: 'Terminal ambre', description: 'Écran cathodique ambre, lignes de balayage et curseur.', scheme: 'dark' },
  { id: 'bios', category: 'tech', label: 'BIOS', description: "Configuration d'un vieux PC : bleu, cadres doubles, jaune.", scheme: 'dark' },
  { id: 'code', category: 'tech', label: 'Éditeur de code', description: 'Coloration syntaxique, ligatures, titres en balises.' },
  { id: 'circuit', category: 'tech', label: 'Circuit imprimé', description: 'Vernis vert, pistes de cuivre et pastilles dorées.', scheme: 'dark' },
  { id: 'blueprint', category: 'tech', label: "Plan d'architecte", description: 'Bleu de tirage, quadrillage et cotes au crayon.', scheme: 'dark' },
  { id: 'futuristic', category: 'tech', label: 'Futuriste', description: 'Interface tête haute, néons cyan et grille.', scheme: 'dark' },
  { id: 'cyberpunk', category: 'tech', label: 'Cyberpunk', description: 'Jaune électrique, glitch et coins biseautés.', scheme: 'dark' },
  { id: 'pixel', category: 'tech', label: 'Pixel', description: 'Police 8 bits, cadres crénelés et étoiles carrées.', scheme: 'dark' },
  { id: 'steampunk', category: 'retro', label: 'Steampunk', description: 'Laiton, parchemin et cadres gravés.' },
  { id: 'bauhaus', category: 'retro', label: 'Bauhaus', description: 'Couleurs primaires, formes géométriques, titres en minuscules.' },
  { id: 'seventies', category: 'retro', label: 'Années 70', description: 'Orange, moutarde et brun, bandes rétro.' },
  { id: 'synthwave', category: 'retro', label: 'Synthwave', description: 'Soleil couchant néon, magenta et violet.', scheme: 'dark' },
  { id: 'military', category: 'retro', label: 'Militaire', description: 'Kaki, pochoir et relevés tactiques.' },
  { id: 'nature', category: 'nature', label: 'Nature', description: 'Sauge, lin et cartes en forme de feuille.' },
  { id: 'ocean', category: 'nature', label: 'Océan', description: 'Lagon turquoise ou abysses, vagues en bas de page.' },
  { id: 'space', category: 'nature', label: 'Spatial', description: 'Ciel étoilé et halo de nébuleuse.', scheme: 'dark' },
  { id: 'volcano', category: 'nature', label: 'Volcan', description: 'Basalte, braises et lueur de lave.', scheme: 'dark' },
  { id: 'brutal', category: 'playful', label: 'Néo-brutal', description: 'Aplats vifs, bordures épaisses et ombres franches.' },
  { id: 'sketch', category: 'playful', label: 'Croquis', description: 'Cahier quadrillé ou ardoise, trait à main levée.' },
  { id: 'candy', category: 'playful', label: 'Bonbon', description: 'Pastels, formes rondes et confettis.' },
  { id: 'comic', category: 'playful', label: 'Bande dessinée', description: 'Cases cernées, lettrage BD et trame en points.' },
];

function readPreference(): ThemePreference {
  const v = readPref(STORAGE_KEY);
  return v === 'light' || v === 'dark' ? v : 'system';
}

function readStyle(): ThemeStyle {
  const v = readPref(STYLE_KEY);
  return themeStyles.find((s) => s.id === v)?.id ?? 'classic';
}

/**
 * Style de nuit, du coucher au lever du soleil : « off » (aucun changement), « same »
 * (même style, en sombre) ou un autre style, toujours en sombre.
 */
export type NightStyle = 'off' | 'same' | ThemeStyle;
const NIGHT_KEY = 'shd-night-style';

function readNightStyle(): NightStyle {
  const v = readPref(NIGHT_KEY);
  if (v === 'same') return v;
  return themeStyles.find((s) => s.id === v)?.id ?? 'off';
}

/** Intervalle de contrôle du passage au jour ou à la nuit. */
const NIGHT_CHECK_MS = 30_000;

function readMotion(): MotionPreference {
  const v = readPref(MOTION_KEY);
  return v === 'full' || v === 'reduced' ? v : 'system';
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
  motion: MotionPreference;
  setMotion: (m: MotionPreference) => void;
  nightStyle: NightStyle;
  setNightStyle: (n: NightStyle) => void;
  /** Le style de nuit est appliqué en ce moment (nuit et style de nuit choisi). */
  nightActive: boolean;
  /** Style réellement affiché (style de nuit compris). */
  appliedStyle: ThemeStyle;
}

const ThemeContext = createContext<ThemeContextValue | null>(null);

export function ThemeProvider({ children }: { children: ReactNode }) {
  const [preference, setPref] = useState<ThemePreference>(readPreference);
  const [style, setStyleState] = useState<ThemeStyle>(readStyle);
  const [osDark, setOsDark] = useState<boolean>(systemDark);
  const [motion, setMotionState] = useState<MotionPreference>(readMotion);
  const [nightStyle, setNightStyleState] = useState<NightStyle>(readNightStyle);
  const [night, setNight] = useState<boolean>(() => isNightAt(new Date()));
  const positionVersion = useHomePositionVersion();

  // Jour ou nuit : recalculé régulièrement et quand la position de la maison devient connue.
  useEffect(() => {
    const check = () => setNight(isNightAt(new Date()));
    check();
    const id = window.setInterval(check, NIGHT_CHECK_MS);
    return () => window.clearInterval(id);
  }, [positionVersion]);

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
        setMotionState(readMotion());
        setNightStyleState(readNightStyle());
      }),
    [],
  );

  const lockedScheme = themeStyles.find((s) => s.id === style)?.scheme ?? null;
  const preferredScheme: 'light' | 'dark' = preference === 'system' ? (osDark ? 'dark' : 'light') : preference;
  const nightActive = night && nightStyle !== 'off';
  const appliedStyle: ThemeStyle = nightActive && nightStyle !== 'same' ? nightStyle : style;
  const resolved = nightActive ? 'dark' : (lockedScheme ?? preferredScheme);

  // Passage automatique au jour ou à la nuit : lent fondu enchaîné (aucun flash, la page
  // Babyphone sert la nuit) ; un choix de l'utilisateur s'applique immédiatement.
  const lastNightActive = useRef(nightActive);
  useEffect(() => {
    const apply = () => {
      document.documentElement.dataset.theme = resolved;
      document.documentElement.dataset.style = appliedStyle;
    };
    const automatic = lastNightActive.current !== nightActive;
    lastNightActive.current = nightActive;
    if (automatic) withViewTransition(apply, 'theme-fade');
    else apply();
  }, [resolved, appliedStyle, nightActive]);

  useEffect(() => {
    document.documentElement.dataset.motion = motion;
    notifyMotionChange();
  }, [motion]);

  const setPreference = useCallback((p: ThemePreference) => {
    setPref(p);
    writePref(STORAGE_KEY, p);
  }, []);

  const setStyle = useCallback((s: ThemeStyle) => {
    setStyleState(s);
    writePref(STYLE_KEY, s);
  }, []);

  const setMotion = useCallback((m: MotionPreference) => {
    setMotionState(m);
    writePref(MOTION_KEY, m);
  }, []);

  const setNightStyle = useCallback((n: NightStyle) => {
    setNightStyleState(n);
    writePref(NIGHT_KEY, n);
  }, []);

  const value = useMemo(
    () => ({
      preference,
      resolved,
      setPreference,
      style,
      setStyle,
      lockedScheme,
      preferredScheme,
      motion,
      setMotion,
      nightStyle,
      setNightStyle,
      nightActive,
      appliedStyle,
    }),
    [preference, resolved, setPreference, style, setStyle, lockedScheme, preferredScheme, motion, setMotion, nightStyle, setNightStyle, nightActive, appliedStyle],
  );
  return <ThemeContext.Provider value={value}>{children}</ThemeContext.Provider>;
}

export function useTheme(): ThemeContextValue {
  const ctx = useContext(ThemeContext);
  if (!ctx) throw new Error('useTheme doit être utilisé dans <ThemeProvider>');
  return ctx;
}
