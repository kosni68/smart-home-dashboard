import { Loader2, Maximize, Play, RefreshCw, VideoOff, Volume2, VolumeX } from 'lucide-react';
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
  const videoRef = useRef<HTMLVideoElement>(null);
  const sessionRef = useRef<StreamSession | null>(null);
  const attemptRef = useRef(0);
  const retryTimer = useRef<number | undefined>(undefined);
  const [state, setState] = useState<PlayerState>({ kind: 'idle' });
  const [active, setActive] = useState(autoPlay);
  const [visible, setVisible] = useState(true);
  const [mutedState, setMuted] = useState(true);
  const [generation, setGeneration] = useState(0);
  const muted = sound === undefined ? mutedState : !sound;
  const onSoundBlockedRef = useRef(onSoundBlocked);
  useEffect(() => {
    onSoundBlockedRef.current = onSoundBlocked;
  }, [onSoundBlocked]);

  const path = useSubstream && camera.sub_path_name ? camera.sub_path_name : camera.path_name;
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

  const scheduleRetry = useCallback((message: string, codecError: boolean) => {
    sessionRef.current?.close();
    sessionRef.current = null;
    if (codecError) {
      setState({ kind: 'error', message, codec: true, retryIn: null });
      return;
    }
    const delay = Math.min(30, 3 * 2 ** attemptRef.current);
    attemptRef.current += 1;
    setState({ kind: 'error', message, codec: false, retryIn: delay });
    window.clearTimeout(retryTimer.current);
    retryTimer.current = window.setTimeout(() => setGeneration((g) => g + 1), delay * 1000);
  }, []);

  useEffect(() => {
    const video = videoRef.current;
    if (!enabled || !video) {
      setState({ kind: 'idle' });
      return;
    }
    let cancelled = false;
    let watchdog: number | undefined;
    let phase: 'starting' | 'playing' = 'starting';
    let settle: ((outcome: Outcome) => void) | null = null;
    const plan = protocolPlan(camera.protocol, codec);
    const codecMessage = `Le codec ${codec ?? 'vidéo de cette caméra'} n'est pas décodable par ce navigateur.`;

    // Pendant le démarrage, un échec fait passer au protocole suivant ;
    // une fois la lecture établie, il déclenche une reconnexion.
    const onFailure = (reason: string, codecIssue = false) => {
      if (cancelled) return;
      if (phase === 'starting') settle?.({ ok: false, reason, codec: codecIssue });
      else scheduleRetry(reason, false);
    };

    const run = async () => {
      if (plan.length === 0) {
        setState({ kind: 'error', codec: true, retryIn: null, message: codecMessage });
        return;
      }
      const failures: { reason: string; codec: boolean }[] = [];
      for (const protocol of plan) {
        if (cancelled) return;
        phase = 'starting';
        setState({ kind: 'connecting', protocol });
        let session: StreamSession | null = null;
        try {
          session = protocol === 'webrtc' ? await startWebrtc(path, video, onFailure) : await startHls(path, video, onFailure);
          if (cancelled) {
            session.close();
            return;
          }
          sessionRef.current = session;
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
            phase = 'playing';
            attemptRef.current = 0;
            setState({ kind: 'playing', protocol });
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
        sessionRef.current = null;
      }
      if (cancelled) return;
      const allCodec = failures.length > 0 && failures.every((f) => f.codec);
      scheduleRetry(allCodec ? codecMessage : failures.map((f) => f.reason).join(' ; '), allCodec);
    };
    void run();

    return () => {
      cancelled = true;
      window.clearTimeout(watchdog);
      window.clearTimeout(retryTimer.current);
      sessionRef.current?.close();
      sessionRef.current = null;
    };
  }, [enabled, path, codec, camera.protocol, generation, scheduleRetry]);

  // La lecture démarre toujours sans le son (autorisé sans geste de l'utilisateur) ;
  // le son demandé est appliqué une fois l'image reçue, puis à chaque changement.
  const playing = state.kind === 'playing';
  useEffect(() => {
    const video = videoRef.current;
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
  }, [muted, volume, playing]);

  const toggleSound = () => (sound === undefined ? setMuted((m) => !m) : onSoundChange?.(!sound));

  const fullscreen = () => {
    const el = containerRef.current;
    if (!el) return;
    if (document.fullscreenElement) void document.exitFullscreen();
    else void el.requestFullscreen?.().catch(() => undefined);
  };

  const retryNow = () => {
    attemptRef.current = 0;
    window.clearTimeout(retryTimer.current);
    setGeneration((g) => g + 1);
  };

  // Sur très grand écran, largeur bornée pour que l'image tienne dans la hauteur de la fenêtre (sans effet en plein écran).
  return (
    <div
      ref={containerRef}
      className={cn('group relative aspect-video w-full overflow-hidden rounded-xl bg-black 2xl:mx-auto 2xl:max-w-[calc((100dvh-12rem)*16/9)]', className)}
    >
      <video ref={videoRef} className="size-full object-contain" playsInline muted={muted} aria-label={`Flux vidéo ${camera.name}`} />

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
              state.kind === 'playing' ? 'bg-good' : state.kind === 'error' ? 'bg-critical' : 'bg-warning animate-pulse-dot',
            )}
            aria-hidden
          />
          {state.kind === 'playing' ? `En direct · ${state.protocol === 'webrtc' ? 'WebRTC' : 'HLS'}` : state.kind === 'error' ? 'Flux perdu' : 'Hors lecture'}
        </span>
      </div>
      {state.kind === 'playing' && (
        <div className="absolute right-2 bottom-2 flex gap-1 opacity-100 transition-opacity sm:opacity-0 sm:group-hover:opacity-100 sm:group-focus-within:opacity-100">
          <button type="button" onClick={toggleSound} className="rounded-lg bg-black/60 p-2 text-white hover:bg-black/80" aria-label={muted ? 'Activer le son' : 'Couper le son'}>
            {muted ? <VolumeX className="size-4" /> : <Volume2 className="size-4" />}
          </button>
          <button type="button" onClick={fullscreen} className="rounded-lg bg-black/60 p-2 text-white hover:bg-black/80" aria-label="Plein écran">
            <Maximize className="size-4" />
          </button>
        </div>
      )}
    </div>
  );
}

function Overlay({ children }: { children: ReactNode }) {
  return <div className="absolute inset-0 flex flex-col items-center justify-center gap-2 bg-black/55 p-4 text-sm text-white">{children}</div>;
}
