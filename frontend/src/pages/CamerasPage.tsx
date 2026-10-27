import { useQuery } from '@tanstack/react-query';
import { Expand, Settings2, Shrink } from 'lucide-react';
import { useState } from 'react';
import { Link } from 'react-router';
import { api, keys } from '@/api/endpoints';
import { AdminOnly } from '@/components/AdminOnly';
import { PageHeader } from '@/components/PageHeader';
import { ErrorState, LoadingState, NotConfigured } from '@/components/states';
import { StatusBadge, TimeAgo, cameraStatus } from '@/components/status';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Select } from '@/components/ui/form';
import { CameraPlayer } from '@/features/cameras/CameraPlayer';
import { cn } from '@/lib/cn';
import type { CameraView } from '@/types/api';

const LAYOUT_KEY = 'shd-camera-layout';

function readLayout(): string | null {
  try {
    return localStorage.getItem(LAYOUT_KEY);
  } catch {
    return null;
  }
}

const gridClasses: Record<string, string> = {
  '1': 'grid-cols-1',
  '2': 'grid-cols-1 md:grid-cols-2',
  '3': 'grid-cols-1 md:grid-cols-2 xl:grid-cols-3',
  '4': 'grid-cols-1 md:grid-cols-2 xl:grid-cols-4',
};

function autoLayout(count: number): string {
  if (count <= 1) return '1';
  if (count <= 4) return '2';
  return '3';
}

export function CamerasPage() {
  const cameras = useQuery({ queryKey: keys.cameras, queryFn: api.cameras, refetchInterval: 30_000 });
  const settings = useQuery({ queryKey: keys.settings, queryFn: api.settings, staleTime: 60_000 });
  const [layout, setLayout] = useState<string>(() => readLayout() ?? 'default');
  const [focused, setFocused] = useState<string | null>(null);

  const display = settings.data?.cameras;
  const maxStreams = display?.max_simultaneous_streams ?? 4;
  const list = (cameras.data ?? []).filter((c) => c.enabled || !focused);
  const enabledCount = list.filter((c) => c.enabled).length;
  const effective = layout === 'default' ? (display?.layout && display.layout !== 'auto' ? display.layout : autoLayout(enabledCount)) : layout;
  const focusedCamera = cameras.data?.find((c) => c.id === focused) ?? null;
  // Flux secondaire (basse définition) seulement pour les vignettes côte à côte.
  const gridSubstream = effective !== '1';

  const changeLayout = (value: string) => {
    setLayout(value);
    try {
      localStorage.setItem(LAYOUT_KEY, value);
    } catch {
      // préférence locale non conservée
    }
  };

  return (
    <>
      <PageHeader
        title="Caméras"
        description={`Flux en direct via la passerelle vidéo · ${maxStreams} flux simultanés au maximum`}
        actions={
          <>
            <label className="flex items-center gap-2 text-sm text-ink-2">
              Disposition
              <Select value={layout} onChange={(e) => changeLayout(e.target.value)} className="h-9 w-40">
                <option value="default">Par défaut</option>
                <option value="1">1 colonne</option>
                <option value="2">2 colonnes</option>
                <option value="3">3 colonnes</option>
                <option value="4">4 colonnes</option>
              </Select>
            </label>
            <AdminOnly>
              <Link to="/settings?tab=cameras">
                <Button size="sm">
                  <Settings2 className="size-4" aria-hidden /> Gérer
                </Button>
              </Link>
            </AdminOnly>
          </>
        }
      />
      {cameras.isLoading && <LoadingState rows={2} />}
      {cameras.isError && <ErrorState error={cameras.error} onRetry={() => void cameras.refetch()} />}
      {cameras.data && cameras.data.length === 0 && (
        <NotConfigured
          description="Aucune caméra n'est configurée."
          steps={['Ouvrez Configuration › Caméras.', 'Ajoutez l’URL RTSP de la caméra (les identifiants restent sur le serveur).']}
          link={{ to: '/settings?tab=cameras', label: 'Ajouter une caméra' }}
        />
      )}

      {focusedCamera ? (
        <div className="flex flex-col gap-3">
          <div className="flex items-center justify-between gap-2">
            <h2 className="text-base font-semibold text-ink">{focusedCamera.name}</h2>
            <Button size="sm" onClick={() => setFocused(null)}>
              <Shrink className="size-4" aria-hidden /> Retour à la grille
            </Button>
          </div>
          <CameraPlayer camera={focusedCamera} />
          <CameraMeta camera={focusedCamera} />
        </div>
      ) : (
        <div className={cn('grid gap-4', gridClasses[effective] ?? gridClasses['2'])}>
          {list.map((camera, index) => (
            <Card key={camera.id} className="flex flex-col gap-2 p-2">
              <CameraPlayer camera={camera} useSubstream={gridSubstream} autoPlay={index < maxStreams} />
              <div className="flex items-center justify-between gap-2 px-1 pb-1">
                <CameraMeta camera={camera} />
                <Button size="sm" variant="ghost" onClick={() => setFocused(camera.id)} aria-label={`Agrandir ${camera.name}`}>
                  <Expand className="size-4" aria-hidden /> Agrandir
                </Button>
              </div>
            </Card>
          ))}
        </div>
      )}
    </>
  );
}

function CameraMeta({ camera }: { camera: CameraView }) {
  return (
    <div className="flex min-w-0 flex-wrap items-center gap-2 text-xs text-ink-2">
      <StatusBadge def={cameraStatus(camera.status.state)} />
      {camera.transcode !== 'none' ? (
        <span>
          Transcodage {camera.status.source_tracks?.join(', ') || 'source'} → H.264
        </span>
      ) : (
        camera.status.tracks.length > 0 && <span>Codecs : {camera.status.tracks.join(', ')}</span>
      )}
      {camera.status.message && <span className="truncate">{camera.status.message}</span>}
      {camera.status.last_check_at && (
        <span className="text-muted">
          vérifiée <TimeAgo iso={camera.status.last_check_at} />
        </span>
      )}
    </div>
  );
}
