/**
 * Lecture des flux de la passerelle MediaMTX, relayés par le reverse proxy :
 * - WebRTC (WHEP) : `/media/webrtc/<chemin>/whep` — latence minimale ;
 * - HLS : `/media/hls/<chemin>/index.m3u8` — compatibilité.
 * Le navigateur ne voit jamais l'URL RTSP ni les identifiants de la caméra.
 */

export type StreamProtocol = 'webrtc' | 'hls';

export class StreamError extends Error {
  readonly kind: 'codec' | 'not_found' | 'unauthorized' | 'network' | 'timeout' | 'unknown';
  constructor(kind: StreamError['kind'], message: string) {
    super(message);
    this.kind = kind;
  }
}

export const VIDEO_CODECS = ['H265', 'H264', 'VP9', 'VP8', 'AV1'];

export function videoCodecOf(tracks: string[]): string | null {
  return tracks.map((t) => t.toUpperCase()).find((t) => VIDEO_CODECS.includes(t)) ?? null;
}

export function webrtcSupports(codec: string | null): boolean {
  if (typeof RTCPeerConnection === 'undefined') return false;
  if (!codec) return true;
  const caps = typeof RTCRtpReceiver !== 'undefined' && RTCRtpReceiver.getCapabilities ? RTCRtpReceiver.getCapabilities('video') : null;
  if (!caps) return codec === 'H264';
  const mime = `video/${codec.toLowerCase()}`;
  return caps.codecs.some((c) => c.mimeType.toLowerCase() === mime);
}

export function hlsNative(): boolean {
  return typeof document !== 'undefined' && document.createElement('video').canPlayType('application/vnd.apple.mpegurl') !== '';
}

/** Types MIME représentatifs d'un codec vidéo en conteneur MP4. */
function codecMimes(codec: string | null): string[] {
  switch (codec) {
    case 'H265':
      return ['video/mp4; codecs="hvc1.1.6.L150.90"', 'video/mp4; codecs="hev1.1.6.L150.90"'];
    case 'VP9':
      return ['video/mp4; codecs="vp09.00.10.08"'];
    case 'AV1':
      return ['video/mp4; codecs="av01.0.05M.08"'];
    default:
      return ['video/mp4; codecs="avc1.42E01E"'];
  }
}

export function hlsSupports(codec: string | null): boolean {
  // La prise en charge native du format HLS n'implique pas celle du codec.
  if (hlsNative()) {
    const video = document.createElement('video');
    if (!codec || codecMimes(codec).some((m) => video.canPlayType(m) !== '')) return true;
  }
  const ms = (window as unknown as { MediaSource?: typeof MediaSource; ManagedMediaSource?: typeof MediaSource }).MediaSource
    ?? (window as unknown as { ManagedMediaSource?: typeof MediaSource }).ManagedMediaSource;
  if (!ms) return false;
  return codecMimes(codec).some((m) => ms.isTypeSupported(m));
}

/**
 * Page ouverte par l'accès à distance Tailscale (nom en `.ts.net`) : le média
 * WebRTC, en UDP vers l'IP locale de la machine Docker, n'y passe pas.
 */
export function remoteAccess(hostname: string = typeof window !== 'undefined' ? window.location.hostname : ''): boolean {
  return /\.ts\.net\.?$/i.test(hostname);
}

/**
 * Ordre des protocoles à essayer selon la préférence et les capacités du
 * navigateur. À distance, « auto » commence par HLS : sinon chaque flux
 * attendrait l'échec du WebRTC (jusqu'à 15 s) avant de basculer.
 */
export function protocolPlan(preference: 'auto' | 'webrtc' | 'hls', codec: string | null, remote: boolean = remoteAccess()): StreamProtocol[] {
  const hlsFirst = preference === 'hls' || (preference === 'auto' && remote);
  const order: StreamProtocol[] = hlsFirst ? ['hls', 'webrtc'] : ['webrtc', 'hls'];
  const supported = order.filter((p) => (p === 'webrtc' ? webrtcSupports(codec) : hlsSupports(codec)));
  if (preference !== 'auto' && supported.includes(preference)) {
    return [preference, ...supported.filter((p) => p !== preference)];
  }
  return supported;
}

export function webrtcUrl(path: string): string {
  return `/media/webrtc/${encodeURIComponent(path)}/whep`;
}

export function hlsUrl(path: string): string {
  return `/media/hls/${encodeURIComponent(path)}/index.m3u8`;
}

function waitIceGathering(pc: RTCPeerConnection, timeoutMs: number): Promise<void> {
  if (pc.iceGatheringState === 'complete') return Promise.resolve();
  return new Promise((resolve) => {
    const timer = window.setTimeout(done, timeoutMs);
    function done() {
      window.clearTimeout(timer);
      pc.removeEventListener('icegatheringstatechange', onChange);
      resolve();
    }
    function onChange() {
      if (pc.iceGatheringState === 'complete') done();
    }
    pc.addEventListener('icegatheringstatechange', onChange);
  });
}

export interface StreamSession {
  close: () => void;
}

/** Session WebRTC via WHEP ; `onFailure` est appelé si la connexion tombe. */
export async function startWebrtc(path: string, video: HTMLVideoElement, onFailure: (reason: string, codec?: boolean) => void): Promise<StreamSession> {
  const pc = new RTCPeerConnection({ iceServers: [] });
  const stream = new MediaStream();
  let location: string | null = null;
  let closed = false;
  const close = () => {
    if (closed) return;
    closed = true;
    pc.close();
    // Libère l'élément : un srcObject resté en place masquerait une lecture HLS ultérieure.
    if (video.srcObject === stream) video.srcObject = null;
    if (location) {
      const target = location.startsWith('/media/') || location.startsWith('http') ? location : `/media/webrtc${location.startsWith('/') ? '' : '/'}${location}`;
      fetch(target, { method: 'DELETE', credentials: 'same-origin' }).catch(() => undefined);
    }
  };
  try {
    pc.addTransceiver('video', { direction: 'recvonly' });
    pc.addTransceiver('audio', { direction: 'recvonly' });
    pc.ontrack = (event) => {
      stream.addTrack(event.track);
      video.srcObject = stream;
    };
    pc.onconnectionstatechange = () => {
      if (!closed && (pc.connectionState === 'failed' || pc.connectionState === 'closed')) onFailure('connexion WebRTC interrompue');
    };
    const offer = await pc.createOffer();
    await pc.setLocalDescription(offer);
    await waitIceGathering(pc, 2000);
    const response = await fetch(webrtcUrl(path), {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/sdp' },
      body: pc.localDescription?.sdp ?? offer.sdp ?? '',
    });
    if (response.status === 401 || response.status === 403) throw new StreamError('unauthorized', 'accès au flux refusé (session expirée ?)');
    if (response.status === 404) throw new StreamError('not_found', 'flux introuvable sur la passerelle vidéo');
    if (!response.ok) {
      const text = (await response.text()).slice(0, 200);
      const codec = /codec/i.test(text);
      throw new StreamError(codec ? 'codec' : 'unknown', codec ? 'codec vidéo non pris en charge par ce navigateur' : `passerelle vidéo : ${response.status} ${text}`);
    }
    location = response.headers.get('Location');
    await pc.setRemoteDescription({ type: 'answer', sdp: await response.text() });
    return { close };
  } catch (error) {
    close();
    if (error instanceof StreamError) throw error;
    throw new StreamError('network', error instanceof Error ? error.message : 'erreur WebRTC');
  }
}

/** Session HLS (hls.js chargé à la demande, ou lecture native sur Safari). */
export async function startHls(path: string, video: HTMLVideoElement, onFailure: (reason: string, codec?: boolean) => void): Promise<StreamSession> {
  const url = hlsUrl(path);
  if (hlsNative()) {
    video.src = url;
    const onError = () => {
      // 3 = MEDIA_ERR_DECODE, 4 = MEDIA_ERR_SRC_NOT_SUPPORTED : codec non décodable.
      const code = video.error?.code ?? 0;
      onFailure(code === 3 || code === 4 ? 'codec vidéo non décodable par ce navigateur (HLS natif)' : 'lecture HLS interrompue', code === 3 || code === 4);
    };
    video.addEventListener('error', onError);
    return {
      close: () => {
        video.removeEventListener('error', onError);
        video.removeAttribute('src');
        video.load();
      },
    };
  }
  const { default: Hls } = await import('hls.js');
  if (!Hls.isSupported()) throw new StreamError('codec', 'HLS non pris en charge par ce navigateur');
  const hls = new Hls({ lowLatencyMode: true, backBufferLength: 10, xhrSetup: (xhr) => {
      xhr.withCredentials = true;
    },
  });
  hls.on(Hls.Events.ERROR, (_event, data) => {
    if (!data.fatal) return;
    // manifestIncompatibleCodecsError, bufferIncompatibleCodecsError... : codec non décodable.
    const codec = /codec/i.test(String(data.details));
    onFailure(codec ? 'codec vidéo non décodable par ce navigateur (HLS)' : data.details === 'manifestLoadError' ? 'flux HLS indisponible' : `erreur HLS : ${data.details}`, codec);
  });
  hls.loadSource(url);
  hls.attachMedia(video);
  return { close: () => hls.destroy() };
}
