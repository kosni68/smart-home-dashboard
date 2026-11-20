import { Loader2, Maximize, Minimize, Play, RefreshCw, VideoOff, Volume2, VolumeX, ZoomIn, ZoomOut } from 'lucide-react';
import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
} from 'react';
import { cn } from '@/lib/cn';
import type { CameraView } from '@/types/api';
import { StreamError, protocolPlan, startHls, startWebrtc, videoCodecOf, type StreamProtocol, type StreamSession } from './stream';
import { MAX_ZOOM, NO_ZOOM, ZOOM_STEP, clampView, sameView, zoomAround, type Point, type ZoomBox, type ZoomView } from './zoom';

type Outcome = { ok: boolean; reason?: string; codec?: boolean };

type PlayerState =
  | { kind: 'idle' }
  | { kind: 'connecting'; protocol: StreamProtocol }
  | { kind: 'playing'; protocol: StreamProtocol }
  | { kind: 'error'; message: string; codec: boolean; retryIn: number | null };

/** Deux éléments vidéo : le flux affiché reste visible pendant que l'autre se connecte. */
type Slot = 0 | 1;

/** Session en cours de lecture et ce qu'elle lit. */
type Active = { session: StreamSession; slot: Slot; protocol: StreamProtocol; path: string; key: string };

/** Geste en cours (glisser ou pincer) : zoom au début du geste et point d'appui de départ. */
type Gesture = { view: ZoomView; from: Point; distance: number };

function backoff(attempt: number): number {
  return Math.min(30, 3 * 2 ** attempt);
}

function pointIn(el: Element, e: { clientX: number; clientY: number }): Point {
  const rect = el.getBoundingClientRect();
  return { x: e.clientX - rect.left, y: e.clientY - rect.top };
}

const zoomLabel = (scale: number) => `×${scale.toLocaleString('fr-FR', { maximumFractionDigits: 1 })}`;

export function CameraPlayer({
  camera,
  useSubstream = false,
  autoPlay = true,
  className,
  sound,
  onSoundChange,
  volume = 1,
  onSoundBlocked,
}: {
  camera: CameraView;
  /** Sous-flux basse résolution, sauf en plein écran où le flux principal est toujours lu. */
  useSubstream?: boolean;
  autoPlay?: boolean;
  className?: string;
  /** Son piloté par la page (babyphone) ; sans cette prop, le bouton du lecteur le coupe ou l'active. */
  sound?: boolean;
  onSoundChange?: (on: boolean) => void;
  /** Volume de 0 à 1. */
  volume?: number;
  /** Le navigateur refuse le son sans geste de l'utilisateur : lecture poursuivie sans le son. */
  onSoundBlocked?: () => void;
}) {
  const containerRef = useRef<HTMLDivElement>(null);
  const videoRefs = useRef<[HTMLVideoElement | null, HTMLVideoElement | null]>([null, null]);
  const activeRef = useRef<Active | null>(null);
  const shownRef = useRef<Slot>(0);
  const attemptRef = useRef(0);
  const retryTimer = useRef<number | undefined>(undefined);
  const [state, setState] = useState<PlayerState>({ kind: 'idle' });
  const [shownSlot, setShownSlot] = useState<Slot>(0);
  /** Changement de flux en cours, l'ancien restant affiché. */
  const [switching, setSwitching] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [height, setHeight] = useState<number | null>(null);
  const [active, setActive] = useState(autoPlay);
  const [visible, setVisible] = useState(true);
  const [fullscreen, setFullscreen] = useState(false);
  const [mutedState, setMuted] = useState(true);
  const [generation, setGeneration] = useState(0);
  const muted = sound === undefined ? mutedState : !sound;
  const onSoundBlockedRef = useRef(onSoundBlocked);
  useEffect(() => {
    onSoundBlockedRef.current = onSoundBlocked;
  }, [onSoundBlocked]);

  // Plein écran : toujours le flux principal, quelle que soit la préférence de la page.
  const path = useSubstream && camera.sub_path_name && !fullscreen ? camera.sub_path_name : camera.path_name;
  const toMain = path === camera.path_name;
  const codec = videoCodecOf(camera.status.tracks);
  const enabled = camera.enabled && active && visible;

  // Ne lit le flux que lorsque la vignette est visible (économie de ressources).
  useEffect(() => {
    const el = containerRef.current;
    if (!el || typeof IntersectionObserver === 'undefined') return;
    const observer = new IntersectionObserver(([entry]) => setVisible(Boolean(entry?.isIntersecting)), { threshold: 0.1 });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  // Zoom, en plein écran seulement : appliqué à un calque qui englobe les deux vidéos,
  // pour qu'il ne saute pas quand le flux principal prend la place du sous-flux.
  const [zoom, setZoom] = useState<ZoomView>(NO_ZOOM);
  const zoomRef = useRef<ZoomView>(NO_ZOOM);
  const pointers = useRef(new Map<number, Point>());
  const gesture = useRef<Gesture | null>(null);
  const [grabbing, setGrabbing] = useState(false);

  const updateZoom = useCallback((change: (view: ZoomView, box: ZoomBox) => ZoomView) => {
    const el = containerRef.current;
    if (!el) return;
    const video = videoRefs.current[shownRef.current];
    const box = { width: el.clientWidth, height: el.clientHeight, videoWidth: video?.videoWidth ?? 0, videoHeight: video?.videoHeight ?? 0 };
    const next = change(zoomRef.current, box);
    if (sameView(next, zoomRef.current)) return;
    zoomRef.current = next;
    setZoom(next);
  }, []);

  const resetZoom = useCallback(() => {
    pointers.current.clear();
    gesture.current = null;
    setGrabbing(false);
    zoomRef.current = NO_ZOOM;
    setZoom(NO_ZOOM);
  }, []);

  /** Zoom centré sur le milieu du lecteur (boutons, clavier). */
  const zoomBy = useCallback(
    (factor: number) =>
      updateZoom((view, box) => {
        const center = { x: box.width / 2, y: box.height / 2 };
        return zoomAround(view, factor, center, center, box);
      }),
    [updateZoom],
  );

  // Plein écran de ce lecteur seulement (pas celui de la page entière, en mode kiosque).
  // En le quittant, l'image retrouve sa taille.
  useEffect(() => {
    const onChange = () => {
      const isFullscreen = document.fullscreenElement != null && document.fullscreenElement === containerRef.current;
      setFullscreen(isFullscreen);
      if (!isFullscreen) resetZoom();
    };
    document.addEventListener('fullscreenchange', onChange);
    return () => document.removeEventListener('fullscreenchange', onChange);
  }, [resetZoom]);

  // Molette (et pincement du pavé tactile, transmis comme une molette avec Ctrl) : zoom sous le curseur.
  // Écouteur natif non passif, pour empêcher le zoom de la page entière.
  useEffect(() => {
    const el = containerRef.current;
    if (!el || !fullscreen) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const delta = e.deltaMode === 1 ? e.deltaY * 16 : e.deltaMode === 2 ? e.deltaY * el.clientHeight : e.deltaY;
      const factor = Math.exp(Math.max(-0.4, Math.min(0.4, -delta * (e.ctrlKey ? 0.01 : 0.003))));
      const at = pointIn(el, e);
      updateZoom((view, box) => zoomAround(view, factor, at, at, box));
    };
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => el.removeEventListener('wheel', onWheel);
  }, [fullscreen, updateZoom]);

  // Clavier : + et - zooment, 0 rend sa taille à l'image.
  useEffect(() => {
    if (!fullscreen) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey || e.metaKey || e.altKey) return;
      if (e.key === '+' || e.key === '=') zoomBy(ZOOM_STEP);
      else if (e.key === '-') zoomBy(1 / ZOOM_STEP);
      else if (e.key === '0') updateZoom(() => NO_ZOOM);
      else return;
      e.preventDefault();
    };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, [fullscreen, zoomBy, updateZoom]);

  // Taille du lecteur changée (rotation d'un téléphone, entrée en plein écran) : image ramenée dans le cadre.
  useEffect(() => {
    const el = containerRef.current;
    if (!el || !fullscreen || typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(() => updateZoom(clampView));
    observer.observe(el);
    return () => observer.disconnect();
  }, [fullscreen, updateZoom]);

  // Un doigt (ou la souris) déplace l'image agrandie ; deux doigts zooment et la déplacent à la fois.
  const startGesture = () => {
    const points = [...pointers.current.values()];
    const [a, b] = points;
    if (!a) {
      gesture.current = null;
      return;
    }
    gesture.current = b
      ? { view: zoomRef.current, from: { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 }, distance: Math.hypot(b.x - a.x, b.y - a.y) }
      : { view: zoomRef.current, from: a, distance: 0 };
  };

  const onPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!fullscreen || (e.pointerType === 'mouse' && e.button !== 0)) return;
    if (e.target instanceof Element && e.target.closest('button')) return;
    e.currentTarget.setPointerCapture?.(e.pointerId);
    pointers.current.set(e.pointerId, pointIn(e.currentTarget, e));
    startGesture();
    setGrabbing(true);
  };

  const onPointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!pointers.current.has(e.pointerId)) return;
    pointers.current.set(e.pointerId, pointIn(e.currentTarget, e));
    const start = gesture.current;
    if (!start) return;
    const [a, b] = [...pointers.current.values()];
    if (!a) return;
    if (b && start.distance > 0) {
      const to = { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
      const factor = Math.hypot(b.x - a.x, b.y - a.y) / start.distance;
      updateZoom((_, box) => zoomAround(start.view, factor, start.from, to, box));
    } else if (!b) {
      updateZoom((_, box) => zoomAround(start.view, 1, start.from, a, box));
    }
  };

  const onPointerEnd = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!pointers.current.delete(e.pointerId)) return;
    // Le doigt restant reprend le geste là où en est l'image, sans saut.
    startGesture();
    if (pointers.current.size === 0) setGrabbing(false);
  };

  // Double-clic : agrandit à cet endroit, ou rend sa taille à l'image.
  const onDoubleClick = (e: ReactMouseEvent<HTMLDivElement>) => {
    if (!fullscreen || (e.target instanceof Element && e.target.closest('button'))) return;
    const at = pointIn(e.currentTarget, e);
    updateZoom((view, box) => (view.scale > 1 ? NO_ZOOM : zoomAround(view, 2.5, at, at, box)));
  };

  const closeActive = useCallback(() => {
    activeRef.current?.session.close();
    activeRef.current = null;
  }, []);

  // Flux remplacé, fermé seulement une fois le nouveau affiché (aucune image noire entre les deux).
  const retiringRef = useRef<StreamSession | null>(null);
  useEffect(() => {
    retiringRef.current?.close();
    retiringRef.current = null;
  }, [shownSlot]);

  useEffect(
    () => () => {
      closeActive();
      retiringRef.current?.close();
      retiringRef.current = null;
    },
    [closeActive],
  );

  const scheduleRetry = useCallback(
    (message: string, codecError: boolean) => {
      closeActive();
      setSwitching(false);
      setNotice(null);
      if (codecError) {
        setState({ kind: 'error', message, codec: true, retryIn: null });
        return;
      }
      const delay = backoff(attemptRef.current);
      attemptRef.current += 1;
      setState({ kind: 'error', message, codec: false, retryIn: delay });
      window.clearTimeout(retryTimer.current);
      retryTimer.current = window.setTimeout(() => setGeneration((g) => g + 1), delay * 1000);
    },
    [closeActive],
  );

  useEffect(() => {
    if (!enabled) {
      closeActive();
      setSwitching(false);
      setNotice(null);
      setState({ kind: 'idle' });
      return;
    }
    const key = `${camera.protocol}|${codec ?? ''}`;
    const previous = activeRef.current;
    // Nouvel essai alors que le flux voulu est déjà lu : rien à faire.
    if (previous && previous.path === path && previous.key === key) {
      attemptRef.current = 0;
      setSwitching(false);
      setNotice(null);
      return;
    }
    const slot: Slot = previous ? (previous.slot === 0 ? 1 : 0) : shownRef.current;
    const video = videoRefs.current[slot];
    if (!video) return;
    let cancelled = false;
    let watchdog: number | undefined;
    let pending: StreamSession | null = null;
    let settle: ((outcome: Outcome) => void) | null = null;
    const plan = protocolPlan(camera.protocol, codec);
    const codecMessage = `Le codec ${codec ?? 'vidéo de cette caméra'} n'est pas décodable par ce navigateur.`;
    if (previous) setSwitching(true);

    // Le nouveau flux a une image : il remplace l'ancien, fermé après son retrait de l'affichage.
    const adopt = (next: Active) => {
      window.clearTimeout(retryTimer.current);
      const replaced = activeRef.current;
      if (replaced) {
        if (replaced.slot === next.slot) replaced.session.close();
        else {
          retiringRef.current?.close();
          retiringRef.current = replaced.session;
        }
      }
      activeRef.current = next;
      shownRef.current = next.slot;
      attemptRef.current = 0;
      setShownSlot(next.slot);
      setSwitching(false);
      setNotice(null);
      setState({ kind: 'playing', protocol: next.protocol });
    };

    // Échec de tous les protocoles : l'ancien flux, s'il est encore lu, reste affiché.
    const fail = (message: string, codecError: boolean) => {
      if (!activeRef.current) {
        scheduleRetry(message, codecError);
        return;
      }
      setSwitching(false);
      setNotice(toMain ? `Flux principal indisponible${codecError ? ' (non décodable par ce navigateur)' : ''} : sous-flux affiché` : null);
      if (codecError) return;
      const delay = backoff(attemptRef.current);
      attemptRef.current += 1;
      window.clearTimeout(retryTimer.current);
      retryTimer.current = window.setTimeout(() => setGeneration((g) => g + 1), delay * 1000);
    };

    const run = async () => {
      if (plan.length === 0) {
        fail(codecMessage, true);
        return;
      }
      const failures: { reason: string; codec: boolean }[] = [];
      for (const protocol of plan) {
        if (cancelled) return;
        if (!previous) setState({ kind: 'connecting', protocol });
        let session: StreamSession | null = null;
        let adopted: Active | null = null;
        // Pendant le démarrage, un échec fait passer au protocole suivant ;
        // une fois la lecture établie, il déclenche une reconnexion.
        const onFailure = (reason: string, codecIssue = false) => {
          if (adopted) {
            if (activeRef.current === adopted) scheduleRetry(reason, false);
            return;
          }
          if (!cancelled) settle?.({ ok: false, reason, codec: codecIssue });
        };
        try {
          session = protocol === 'webrtc' ? await startWebrtc(path, video, onFailure) : await startHls(path, video, onFailure);
          if (cancelled) {
            session.close();
            return;
          }
          pending = session;
          video.muted = true;
          void video.play().catch(() => undefined);
          // Sans image après 15 s, l'essai est considéré comme un échec.
          const outcome = await new Promise<Outcome>((resolve) => {
            const onPlaying = () => resolve({ ok: true });
            video.addEventListener('playing', onPlaying, { once: true });
            settle = (o) => {
              video.removeEventListener('playing', onPlaying);
              resolve(o);
            };
            watchdog = window.setTimeout(() => settle?.({ ok: false, reason: 'aucune image reçue (codec non décodable ou caméra injoignable)' }), 15_000);
          });
          window.clearTimeout(watchdog);
          settle = null;
          if (cancelled) return;
          if (outcome.ok) {
            pending = null;
            adopted = { session, slot, protocol, path, key };
            adopt(adopted);
            return;
          }
          failures.push({ reason: outcome.reason ?? 'échec de lecture', codec: outcome.codec ?? false });
        } catch (error) {
          failures.push({
            reason: error instanceof Error ? error.message : String(error),
            codec: error instanceof StreamError && error.kind === 'codec',
          });
        }
        session?.close();
        pending = null;
      }
      if (cancelled) return;
      const allCodec = failures.length > 0 && failures.every((f) => f.codec);
      fail(allCodec ? codecMessage : failures.map((f) => f.reason).join(' ; '), allCodec);
    };
    void run();

    // Le flux en lecture n'est pas fermé ici : il reste affiché jusqu'à ce que le suivant ait une image.
    return () => {
      cancelled = true;
      window.clearTimeout(watchdog);
      window.clearTimeout(retryTimer.current);
      pending?.close();
    };
  }, [enabled, path, toMain, codec, camera.protocol, generation, scheduleRetry, closeActive]);

  // La lecture démarre toujours sans le son (autorisé sans geste de l'utilisateur) ;
  // le son demandé est appliqué une fois l'image reçue, puis à chaque changement.
  const playing = state.kind === 'playing';
  useEffect(() => {
    const video = videoRefs.current[shownSlot];
    if (!video) return;
    video.volume = Math.min(1, Math.max(0, volume));
    if (!playing) return;
    video.muted = muted;
    if (muted) return;
    const blocked = () => {
      video.muted = true;
      setMuted(true);
      void video.play().catch(() => undefined);
      onSoundBlockedRef.current?.();
    };
    if (video.paused) {
      video.play().catch(blocked);
      return;
    }
    // Certains navigateurs mettent en pause la vidéo dont le son est activé sans geste de l'utilisateur.
    video.addEventListener('pause', blocked, { once: true });
    const timer = window.setTimeout(() => video.removeEventListener('pause', blocked), 1000);
    return () => {
      window.clearTimeout(timer);
      video.removeEventListener('pause', blocked);
    };
  }, [muted, volume, playing, shownSlot]);

  // Définition de l'image affichée (peut changer en cours de lecture) ; le zoom suit son nouveau format.
  useEffect(() => {
    const video = videoRefs.current[shownSlot];
    if (!video || !playing) {
      setHeight(null);
      return;
    }
    const update = () => {
      setHeight(video.videoHeight > 0 ? video.videoHeight : null);
      updateZoom(clampView);
    };
    update();
    video.addEventListener('resize', update);
    return () => video.removeEventListener('resize', update);
  }, [shownSlot, playing, updateZoom]);

  const toggleSound = () => (sound === undefined ? setMuted((m) => !m) : onSoundChange?.(!sound));

  const toggleFullscreen = () => {
    const el = containerRef.current;
    if (!el) return;
    // En mode kiosque, la page est déjà en plein écran : le lecteur s'y superpose.
    if (document.fullscreenElement === el) void document.exitFullscreen().catch(() => undefined);
    else void el.requestFullscreen?.().catch(() => undefined);
  };

  const retryNow = () => {
    attemptRef.current = 0;
    window.clearTimeout(retryTimer.current);
    setGeneration((g) => g + 1);
  };

  const status = (() => {
    if (state.kind === 'playing' && switching) return toMain ? 'Passage au flux principal…' : 'Retour au sous-flux…';
    if (state.kind === 'playing') return `En direct · ${state.protocol === 'webrtc' ? 'WebRTC' : 'HLS'}${height ? ` · ${height}p` : ''}`;
    return state.kind === 'error' ? 'Flux perdu' : 'Hors lecture';
  })();

  const zoomed = zoom.scale > 1;

  // Sur très grand écran, largeur bornée pour que l'image tienne dans la hauteur de la fenêtre (sans effet en plein écran).
  return (
    <div
      ref={containerRef}
      className={cn(
        'group relative aspect-video w-full overflow-hidden rounded-xl bg-black 2xl:mx-auto 2xl:max-w-[calc((100dvh-12rem)*16/9)]',
        // En plein écran, les gestes du doigt reviennent au zoom et non au navigateur.
        fullscreen && 'touch-none select-none',
        fullscreen && zoomed && (grabbing ? 'cursor-grabbing' : 'cursor-grab'),
        className,
      )}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerEnd}
      onPointerCancel={onPointerEnd}
      onDoubleClick={onDoubleClick}
    >
      <div
        data-testid="camera-zoom"
        className={cn('absolute inset-0 origin-top-left', !grabbing && 'transition-transform duration-150 ease-out')}
        style={zoomed ? { transform: `translate(${zoom.x}px, ${zoom.y}px) scale(${zoom.scale})` } : undefined}
      >
        {([0, 1] as const).map((slot) => (
          <video
            key={slot}
            ref={(el) => {
              videoRefs.current[slot] = el;
            }}
            className={cn('absolute inset-0 size-full object-contain', slot !== shownSlot && 'opacity-0')}
            playsInline
            muted={slot !== shownSlot || muted}
            aria-hidden={slot !== shownSlot || undefined}
            aria-label={slot === shownSlot ? `Flux vidéo ${camera.name}` : undefined}
          />
        ))}
      </div>

      {!camera.enabled && (
        <Overlay>
          <VideoOff className="size-6" aria-hidden />
          <span>Caméra désactivée</span>
        </Overlay>
      )}
      {camera.enabled && !active && (
        <Overlay>
          <button type="button" onClick={() => setActive(true)} className="flex flex-col items-center gap-2 rounded-xl px-4 py-3 hover:bg-white/10">
            <Play className="size-8" aria-hidden />
            <span>Afficher le flux</span>
          </button>
        </Overlay>
      )}
      {state.kind === 'connecting' && (
        <Overlay>
          <Loader2 className="size-6 animate-spin" aria-hidden />
          <span>Connexion au flux ({state.protocol === 'webrtc' ? 'WebRTC' : 'HLS'})…</span>
        </Overlay>
      )}
      {state.kind === 'error' && (
        <Overlay>
          <VideoOff className="size-6" aria-hidden />
          <span className="max-w-xs text-center">{state.message}</span>
          {state.codec ? (
            <span className="max-w-xs text-center text-xs text-white/70">
              Activez le transcodage H.264 de cette caméra (Configuration › Caméras) ou utilisez un navigateur compatible H.265.
            </span>
          ) : (
            state.retryIn !== null && <span className="text-xs text-white/70">Nouvelle tentative automatique dans {state.retryIn} s</span>
          )}
          <button type="button" onClick={retryNow} className="mt-1 inline-flex items-center gap-1.5 rounded-lg bg-white/15 px-3 py-1.5 text-sm hover:bg-white/25">
            <RefreshCw className="size-4" aria-hidden /> Réessayer
          </button>
        </Overlay>
      )}

      <div className="pointer-events-none absolute inset-x-0 top-0 flex items-center justify-between gap-2 bg-gradient-to-b from-black/60 to-transparent px-3 py-2 text-xs text-white">
        <span className="truncate font-medium">
          {camera.name}
          {camera.location ? ` · ${camera.location}` : ''}
        </span>
        <span className="inline-flex shrink-0 items-center gap-1.5">
          <span
            className={cn(
              'size-2 rounded-full',
              state.kind === 'playing' && !switching ? 'bg-good' : state.kind === 'error' ? 'bg-critical' : 'bg-warning animate-pulse-dot',
            )}
            aria-hidden
          />
          {status}
        </span>
      </div>
      {state.kind === 'playing' && notice && (
        <div className="pointer-events-none absolute bottom-2 left-2 max-w-[70%] rounded-lg bg-black/60 px-2 py-1 text-xs text-white">{notice}</div>
      )}
      {state.kind === 'playing' && (
        <div className="absolute right-2 bottom-2 flex gap-1 opacity-100 transition-opacity sm:opacity-0 sm:group-hover:opacity-100 sm:group-focus-within:opacity-100">
          {fullscreen && (
            <>
              <button
                type="button"
                onClick={() => zoomBy(1 / ZOOM_STEP)}
                disabled={!zoomed}
                className="rounded-lg bg-black/60 p-2 text-white hover:bg-black/80 disabled:opacity-40 disabled:hover:bg-black/60"
                aria-label="Zoom arrière"
                title="Zoom arrière (molette, touche -)"
              >
                <ZoomOut className="size-4" />
              </button>
              {zoomed && (
                <button
                  type="button"
                  onClick={() => updateZoom(() => NO_ZOOM)}
                  className="min-w-12 rounded-lg bg-black/60 px-2 text-xs font-medium text-white tabular-nums hover:bg-black/80"
                  aria-label={`Zoom ${zoomLabel(zoom.scale)} : revenir à la taille normale`}
                  title="Taille normale (double-clic, touche 0)"
                >
                  {zoomLabel(zoom.scale)}
                </button>
              )}
              <button
                type="button"
                onClick={() => zoomBy(ZOOM_STEP)}
                disabled={zoom.scale >= MAX_ZOOM}
                className="rounded-lg bg-black/60 p-2 text-white hover:bg-black/80 disabled:opacity-40 disabled:hover:bg-black/60"
                aria-label="Zoom avant"
                title="Zoom avant (molette, double-clic, touche +, pincement)"
              >
                <ZoomIn className="size-4" />
              </button>
            </>
          )}
          <button type="button" onClick={toggleSound} className="rounded-lg bg-black/60 p-2 text-white hover:bg-black/80" aria-label={muted ? 'Activer le son' : 'Couper le son'}>
            {muted ? <VolumeX className="size-4" /> : <Volume2 className="size-4" />}
          </button>
          <button
            type="button"
            onClick={toggleFullscreen}
            className="rounded-lg bg-black/60 p-2 text-white hover:bg-black/80"
            aria-label={fullscreen ? 'Quitter le plein écran' : 'Plein écran'}
          >
            {fullscreen ? <Minimize className="size-4" /> : <Maximize className="size-4" />}
          </button>
        </div>
      )}
    </div>
  );
}

function Overlay({ children }: { children: ReactNode }) {
  return <div className="absolute inset-0 flex flex-col items-center justify-center gap-2 bg-black/55 p-4 text-sm text-white">{children}</div>;
}
