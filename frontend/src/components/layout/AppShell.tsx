import { useQuery } from '@tanstack/react-query';
import {
  Activity,
  AirVent,
  Baby,
  BellRing,
  Blinds,
  CloudSun,
  DoorOpen,
  Flame,
  Flower2,
  Home,
  LayoutDashboard,
  ListTree,
  LogIn,
  LogOut,
  Map as MapIcon,
  MapPinned,
  Menu,
  Monitor,
  Moon,
  Network,
  Octagon,
  Plug,
  Settings,
  Sun,
  Thermometer,
  Video,
  Warehouse,
  Workflow,
  X,
  Zap,
  type LucideIcon,
} from 'lucide-react';
import { useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { Link, NavLink, useLocation } from 'react-router';
import { api, keys } from '@/api/endpoints';
import { HouseModeButton } from '@/features/house/HouseMode';
import { useAuth } from '@/hooks/useAuth';
import { useRealtime } from '@/hooks/useRealtime';
import { useTheme, type ThemePreference } from '@/hooks/useTheme';
import { cn } from '@/lib/cn';
import { useReducedMotion } from '@/lib/motion';

export interface NavItem {
  to: string;
  label: string;
  icon: LucideIcon;
  /** Module masquable : entrée absente tant qu'il est masqué. */
  module?: 'babyphone';
}

export interface NavSection {
  /** Intitulé de la rubrique ; absent pour les vues générales en tête du menu. */
  title?: string;
  /**
   * `use` : pages de consultation et de commande, en haut du menu.
   * `admin` : réglages et outils de diagnostic, regroupés en bas sous un séparateur.
   */
  zone: 'use' | 'admin';
  items: NavItem[];
}

export const navSections: NavSection[] = [
  {
    zone: 'use',
    items: [
      { to: '/', label: "Vue d'ensemble", icon: LayoutDashboard },
      { to: '/plan', label: 'Plan de la maison', icon: MapIcon },
      { to: '/location', label: 'Localisation', icon: MapPinned },
    ],
  },
  {
    title: 'Surveillance',
    zone: 'use',
    items: [
      { to: '/cameras', label: 'Caméras', icon: Video },
      { to: '/babyphone', label: 'Babyphone', icon: Baby, module: 'babyphone' },
      { to: '/smoke', label: 'Détecteurs de fumée', icon: Flame },
      { to: '/alerts', label: 'Alertes et événements', icon: BellRing },
    ],
  },
  {
    title: 'Climat et énergie',
    zone: 'use',
    items: [
      { to: '/temperatures', label: 'Températures', icon: Thermometer },
      { to: '/weather', label: 'Météo', icon: CloudSun },
      { to: '/allergies', label: 'Pollens et allergies', icon: Flower2 },
      { to: '/energy', label: 'Photovoltaïque et énergie', icon: Zap },
    ],
  },
  {
    title: 'Pilotage',
    zone: 'use',
    items: [
      { to: '/shutters', label: 'Volets roulants', icon: Blinds },
      { to: '/switches', label: 'Prises et interrupteurs', icon: Plug },
      { to: '/gates', label: 'Garage et portail', icon: Warehouse },
      { to: '/climate', label: 'Climatisation', icon: AirVent },
    ],
  },
  {
    title: 'Réglages',
    zone: 'admin',
    items: [
      { to: '/automations', label: 'Scénarios', icon: Workflow },
      { to: '/rooms', label: 'Pièces et équipements', icon: DoorOpen },
      { to: '/settings', label: 'Configuration', icon: Settings },
    ],
  },
  {
    title: 'Diagnostic',
    zone: 'admin',
    items: [
      { to: '/health', label: 'Santé du système', icon: Activity },
      { to: '/network', label: 'Scanner réseau', icon: Network },
      { to: '/mqtt', label: 'Explorateur MQTT', icon: ListTree },
    ],
  },
];

export const navItems: NavItem[] = navSections.flatMap((s) => s.items);

function NavGroup({ section, alertCount, onNavigate }: { section: NavSection; alertCount: number; onNavigate?: () => void }) {
  const reducedMotion = useReducedMotion();
  const titleId = useId();
  return (
    <div role={section.title ? 'group' : undefined} aria-labelledby={section.title ? titleId : undefined} className="flex flex-col gap-0.5">
      {section.title && (
        <p id={titleId} className="px-3 pb-0.5 text-xs font-semibold tracking-wide text-muted uppercase">
          {section.title}
        </p>
      )}
      {section.items.map(({ to, label, icon: Icon }) => (
        <NavLink
          key={to}
          to={to}
          end={to === '/'}
          // Fondu entre les pages (API View Transitions, styles/index.css) ; ignoré par les navigateurs qui ne la gèrent pas.
          viewTransition={!reducedMotion}
          onClick={onNavigate}
          className={({ isActive }) =>
            cn(
              'flex items-center gap-3 rounded-lg px-3 py-1.5 text-sm font-medium transition-colors',
              isActive ? 'bg-accent-soft text-accent-ink' : 'text-ink-2 hover:bg-surface-2 hover:text-ink',
            )
          }
        >
          <Icon className="size-4.5 shrink-0" aria-hidden />
          <span className="truncate">{label}</span>
          {to === '/alerts' && alertCount > 0 && (
            <span className="ml-auto rounded-full bg-critical px-1.5 text-xs font-semibold text-white" aria-label={`${alertCount} alertes actives`}>
              {alertCount}
            </span>
          )}
        </NavLink>
      ))}
    </div>
  );
}

function NavLinks({ onNavigate, alertCount, sections }: { onNavigate?: () => void; alertCount: number; sections: NavSection[] }) {
  const zone = (z: NavSection['zone']) =>
    sections.filter((s) => s.zone === z).map((s) => <NavGroup key={s.title ?? 'accueil'} section={s} alertCount={alertCount} onNavigate={onNavigate} />);
  return (
    // Consultation en haut ; réglages et diagnostic poussés en bas, sous un séparateur, quand la hauteur le permet.
    <nav aria-label="Navigation principale" className="flex flex-1 flex-col gap-4">
      <div className="flex flex-col gap-4">{zone('use')}</div>
      <div className="mt-auto flex flex-col gap-4 border-t border-line pt-4">{zone('admin')}</div>
    </nav>
  );
}

const themeCycle: Record<ThemePreference, { next: ThemePreference; icon: LucideIcon; label: string }> = {
  system: { next: 'light', icon: Monitor, label: 'Thème : système' },
  light: { next: 'dark', icon: Sun, label: 'Thème : clair' },
  dark: { next: 'system', icon: Moon, label: 'Thème : sombre' },
};

function ConnectionIndicator() {
  const { state } = useRealtime();
  const label = state === 'open' ? 'Temps réel actif' : state === 'connecting' ? 'Connexion temps réel…' : 'Temps réel interrompu';
  return (
    <span className="hidden items-center gap-1.5 text-xs text-ink-2 sm:inline-flex" title={label}>
      <span
        className={cn(
          'size-2 rounded-full',
          state === 'open' ? 'bg-good' : state === 'connecting' ? 'animate-pulse-dot bg-warning' : 'bg-critical',
        )}
        aria-hidden
      />
      {label}
    </span>
  );
}

export function AppShell({ children }: { children: ReactNode }) {
  const [menuOpen, setMenuOpen] = useState(false);
  const { user, logout, canView } = useAuth();
  const { preference, setPreference, lockedScheme, nightActive } = useTheme();
  // Mode imposé : style toujours sombre, ou style de nuit jusqu'au lever du soleil.
  const themeLock = nightActive ? 'Sombre, style de nuit jusqu’au lever du soleil' : lockedScheme ? 'Sombre, imposé par le style' : null;
  const location = useLocation();
  const alerts = useQuery({ queryKey: keys.alerts('active', 0), queryFn: () => api.alerts('active', 50, 0), enabled: canView, refetchInterval: 60_000 });
  const settings = useQuery({ queryKey: keys.settings, queryFn: api.settings, enabled: canView, staleTime: 30_000 });
  const alertCount = alerts.data?.items.length ?? 0;
  const emergency = settings.data?.automation?.emergency_stop ?? false;
  const modules = { babyphone: settings.data?.babyphone?.enabled ?? false };
  const sections = navSections
    .map((s) => ({ ...s, items: s.items.filter((n) => !n.module || modules[n.module]) }))
    .filter((s) => s.items.length > 0);
  const items = sections.flatMap((s) => s.items);
  const theme = themeCycle[preference];
  const ThemeIcon = theme.icon;
  // Sur un écran bas, le menu défile : garder visible l'entrée de la page affichée,
  // y compris quand un module masquable apparaît au-dessus après le chargement des réglages.
  const sidebarRef = useRef<HTMLDivElement>(null);
  const itemCount = items.length;
  useEffect(() => {
    sidebarRef.current?.querySelector('[aria-current="page"]')?.scrollIntoView?.({ block: 'nearest' });
  }, [location.pathname, itemCount]);
  const current = items.find((n) => (n.to === '/' ? location.pathname === '/' : location.pathname.startsWith(n.to)));

  return (
    <div className="min-h-dvh lg:grid lg:grid-cols-[16rem_1fr]">
      <div className="hidden border-r border-line bg-surface lg:block">
      <aside className="sticky top-0 flex h-dvh flex-col gap-4 px-3 py-4">
        <Link to="/" className="flex items-center gap-2 px-2 text-base font-semibold text-ink">
          <span className="grid size-8 place-items-center rounded-lg bg-accent text-on-accent">
            <Home className="size-4.5" aria-hidden />
          </span>
          Maison connectée
        </Link>
        <div ref={sidebarRef} className="flex flex-1 flex-col overflow-y-auto">
          <NavLinks alertCount={alertCount} sections={sections} />
        </div>
      </aside>
      </div>

      {menuOpen && (
        <div className="fixed inset-0 z-40 lg:hidden" role="dialog" aria-modal="true" aria-label="Menu de navigation">
          <button type="button" className="absolute inset-0 bg-black/40" aria-label="Fermer le menu" onClick={() => setMenuOpen(false)} />
          <div className="absolute inset-y-0 left-0 flex w-72 max-w-[85vw] animate-fade-in flex-col gap-4 overflow-y-auto bg-surface px-3 py-4 shadow-xl">
            <div className="flex items-center justify-between px-2">
              <span className="text-base font-semibold text-ink">Maison connectée</span>
              <button type="button" onClick={() => setMenuOpen(false)} className="rounded-lg p-2 text-ink-2 hover:bg-surface-2" aria-label="Fermer le menu">
                <X className="size-5" />
              </button>
            </div>
            <NavLinks alertCount={alertCount} sections={sections} onNavigate={() => setMenuOpen(false)} />
          </div>
        </div>
      )}

      <div className="flex min-w-0 flex-col">
        <header className="app-header sticky top-0 z-30 flex h-14 items-center gap-2 border-b border-line bg-surface/95 px-3 backdrop-blur sm:px-5">
          <button
            type="button"
            className="rounded-lg p-2 text-ink-2 hover:bg-surface-2 lg:hidden"
            onClick={() => setMenuOpen(true)}
            aria-label="Ouvrir le menu"
            aria-expanded={menuOpen}
          >
            <Menu className="size-5" />
          </button>
          <span className="truncate text-sm font-medium text-ink lg:hidden">{current?.label ?? 'Maison connectée'}</span>
          <div className="ml-auto flex items-center gap-1 sm:gap-3">
            <ConnectionIndicator />
            {canView && <HouseModeButton />}
            {alertCount > 0 && (
              <Link to="/alerts" className="inline-flex items-center gap-1 rounded-lg px-2 py-1 text-sm text-ink hover:bg-surface-2" aria-label={`${alertCount} alertes actives`}>
                <BellRing className="size-4 text-critical" aria-hidden />
                <span className="tabular">{alertCount}</span>
              </Link>
            )}
            <button
              type="button"
              onClick={() => setPreference(theme.next)}
              disabled={themeLock !== null}
              className="rounded-lg p-2 text-ink-2 hover:bg-surface-2 disabled:cursor-not-allowed disabled:opacity-50 disabled:hover:bg-transparent"
              aria-label={themeLock ? `Thème : ${themeLock.charAt(0).toLowerCase()}${themeLock.slice(1)}` : `${theme.label} (cliquer pour changer)`}
              title={themeLock ?? theme.label}
            >
              {nightActive ? <Moon className="size-4.5" /> : <ThemeIcon className="size-4.5" />}
            </button>
            {user ? (
              <div className="flex items-center gap-2">
                <span className="hidden text-sm text-ink-2 md:inline">
                  {user.username} · {user.role === 'admin' ? 'administrateur' : 'lecteur'}
                </span>
                <button type="button" onClick={() => void logout()} className="rounded-lg p-2 text-ink-2 hover:bg-surface-2" aria-label="Se déconnecter" title="Se déconnecter">
                  <LogOut className="size-4.5" />
                </button>
              </div>
            ) : (
              <Link to="/login" className="inline-flex items-center gap-1.5 rounded-lg px-2 py-1.5 text-sm text-accent hover:bg-surface-2">
                <LogIn className="size-4" aria-hidden /> Connexion
              </Link>
            )}
          </div>
        </header>
        {emergency && (
          <div role="alert" className="flex items-center gap-2 border-b border-critical/40 bg-critical-soft px-4 py-2 text-sm text-ink sm:px-6">
            <Octagon className="size-4 text-critical" aria-hidden />
            <strong>Arrêt d'urgence actif :</strong> aucune commande automatisée n'est envoyée aux équipements.
            <Link to="/automations" className="ml-auto text-accent hover:underline">
              Gérer
            </Link>
          </div>
        )}
        {/* Pas de largeur maximale : les grands écrans affichent davantage de colonnes plutôt que des marges. */}
        <main className="page-main w-full flex-1 px-4 py-5 sm:px-6 sm:py-6">{children}</main>
      </div>
    </div>
  );
}
