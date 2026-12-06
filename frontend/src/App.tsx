import { Loader2 } from 'lucide-react';
import { lazy, Suspense, type ComponentType, type ReactNode } from 'react';
import { Navigate, Outlet, RouterProvider, createBrowserRouter, useLocation } from 'react-router';
import { AppShell } from '@/components/layout/AppShell';
import { ErrorState, LoadingState } from '@/components/states';
import { useDevicePrefsSync } from '@/features/personalization/devicePrefs';
import { SunPositionSync } from '@/features/personalization/SunPositionSync';
import { useAuth } from '@/hooks/useAuth';
import { RealtimeProvider } from '@/hooks/useRealtime';
import { LoginPage } from '@/pages/LoginPage';

function page(loader: () => Promise<unknown>, name: string) {
  const Component = lazy(async () => ({ default: ((await loader()) as Record<string, ComponentType>)[name]! }));
  return (
    <Suspense fallback={<LoadingState />}>
      <Component />
    </Suspense>
  );
}

function FullPage({ children }: { children: ReactNode }) {
  return <div className="grid min-h-dvh place-items-center p-4">{children}</div>;
}

/** Pages authentifiées ; `shell` : navigation et en-tête (absents en mode kiosque). */
function ProtectedLayout({ shell = true }: { shell?: boolean }) {
  const { loading, error, canView, me, user } = useAuth();
  const location = useLocation();
  // Personnalisation de l'appareil restaurée avant d'afficher les pages, qui la lisent à leur ouverture.
  const prefsReady = useDevicePrefsSync(canView ? (user?.id ?? 'invité') : null, Boolean(user));
  if (loading || (canView && !prefsReady)) {
    return (
      <FullPage>
        <Loader2 className="size-8 animate-spin text-accent" aria-label="Chargement" />
      </FullPage>
    );
  }
  if (error && !me) {
    return (
      <FullPage>
        <div className="w-full max-w-lg">
          <ErrorState title="Le serveur du tableau de bord ne répond pas" error={error} onRetry={() => window.location.reload()} />
        </div>
      </FullPage>
    );
  }
  if (!canView) return <Navigate to="/login" replace state={{ from: location.pathname }} />;
  return (
    <RealtimeProvider enabled>
      <SunPositionSync />
      {shell ? (
        <AppShell>
          <Outlet />
        </AppShell>
      ) : (
        <Outlet />
      )}
    </RealtimeProvider>
  );
}

const router = createBrowserRouter([
  { path: '/login', element: <LoginPage /> },
  {
    element: <ProtectedLayout shell={false} />,
    children: [{ path: 'kiosk', element: page(() => import('@/pages/KioskPage'), 'KioskPage') }],
  },
  {
    element: <ProtectedLayout />,
    children: [
      { index: true, element: page(() => import('@/pages/OverviewPage'), 'OverviewPage') },
      { path: 'cameras', element: page(() => import('@/pages/CamerasPage'), 'CamerasPage') },
      { path: 'smoke', element: page(() => import('@/pages/SmokeDetectorsPage'), 'SmokeDetectorsPage') },
      { path: 'babyphone', element: page(() => import('@/pages/BabyphonePage'), 'BabyphonePage') },
      { path: 'temperatures', element: page(() => import('@/pages/TemperaturesPage'), 'TemperaturesPage') },
      { path: 'plan', element: page(() => import('@/pages/FloorPlanPage'), 'FloorPlanPage') },
      { path: 'location', element: page(() => import('@/pages/LocationPage'), 'LocationPage') },
      { path: 'rooms', element: page(() => import('@/pages/RoomsPage'), 'RoomsPage') },
      { path: 'shutters', element: page(() => import('@/pages/ShuttersPage'), 'ShuttersPage') },
      { path: 'switches', element: page(() => import('@/pages/SwitchesPage'), 'SwitchesPage') },
      { path: 'gates', element: page(() => import('@/pages/GatesPage'), 'GatesPage') },
      { path: 'climate', element: page(() => import('@/pages/ClimatePage'), 'ClimatePage') },
      { path: 'weather', element: page(() => import('@/pages/WeatherPage'), 'WeatherPage') },
      { path: 'allergies', element: page(() => import('@/pages/AllergiesPage'), 'AllergiesPage') },
      { path: 'energy', element: page(() => import('@/pages/EnergyPage'), 'EnergyPage') },
      { path: 'automations', element: page(() => import('@/pages/AutomationsPage'), 'AutomationsPage') },
      { path: 'alerts', element: page(() => import('@/pages/AlertsPage'), 'AlertsPage') },
      { path: 'settings', element: page(() => import('@/pages/SettingsPage'), 'SettingsPage') },
      { path: 'health', element: page(() => import('@/pages/HealthPage'), 'HealthPage') },
      { path: 'network', element: page(() => import('@/pages/NetworkPage'), 'NetworkPage') },
      { path: 'mqtt', element: page(() => import('@/pages/MqttExplorerPage'), 'MqttExplorerPage') },
      // Ancienne adresse de la page de diagnostic.
      { path: 'diagnostic/mqtt', element: <Navigate to="/mqtt" replace /> },
      { path: '*', element: <Navigate to="/" replace /> },
    ],
  },
]);

export function App() {
  return <RouterProvider router={router} />;
}
