import { Loader2, Maximize, Minimize, Play, RefreshCw, VideoOff, Volume2, VolumeX } from 'lucide-react';
import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { cn } from '@/lib/cn';
import type { CameraView } from '@/types/api';
import { StreamError, protocolPlan, startHls, startWebrtc, videoCodecOf, type StreamProtocol, type StreamSession } from './stream';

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

function backoff(attempt: number): number {
  return Math.min(30, 3 * 2 ** attempt);
}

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

  // Plein écran de ce lecteur seulement (pas celui de la page entière, en mode kiosque).
  useEffect(() => {
    const onChange = () => setFullscreen(document.fullscreenElement != null && document.fullscreenElement === containerRef.current);
    document.addEventListener('fullscreenchange', onChange);
    return () => document.removeEventListener('fullscreenchange', onChange);
  }, []);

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

  // Définition de l'image affichée (peut changer en cours de lecture).
  useEffect(() => {
    const video = videoRefs.current[shownSlot];
    if (!video || !playing) {
      setHeight(null);
      return;
    }
    const update = () => setHeight(video.videoHeight > 0 ? video.videoHeight : null);
    update();
    video.addEventListener('resize', update);
    return () => video.removeEventListener('resize', update);
  }, [shownSlot, playing]);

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

  // Sur très grand écran, largeur bornée pour que l'image tienne dans la hauteur de la fenêtre (sans effet en plein écran).
  return (
    <div
      ref={containerRef}
      className={cn('group relative aspect-video w-full overflow-hidden rounded-xl bg-black 2xl:mx-auto 2xl:max-w-[calc((100dvh-12rem)*16/9)]', className)}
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
