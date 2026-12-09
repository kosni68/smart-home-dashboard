import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { protocolPlan, remoteAccess } from '@/features/cameras/stream';

describe('accès à distance Tailscale', () => {
  it('reconnaît un nom MagicDNS en .ts.net', () => {
    expect(remoteAccess('maison.tail1234.ts.net')).toBe(true);
    expect(remoteAccess('MAISON.TAIL1234.TS.NET')).toBe(true);
    expect(remoteAccess('maison.tail1234.ts.net.')).toBe(true);
  });

  it("ne confond pas l'accès local avec l'accès à distance", () => {
    expect(remoteAccess('192.168.1.20')).toBe(false);
    expect(remoteAccess('localhost')).toBe(false);
    expect(remoteAccess('maison.local')).toBe(false);
    expect(remoteAccess('ts.net.exemple.fr')).toBe(false);
    expect(remoteAccess('monts.net')).toBe(false);
  });
});

describe('ordre des protocoles vidéo', () => {
  beforeEach(() => {
    // WebRTC et HLS (MediaSource) disponibles, quel que soit le codec.
    vi.stubGlobal('RTCPeerConnection', class {});
    vi.stubGlobal('MediaSource', { isTypeSupported: () => true });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('commence par WebRTC en local', () => {
    expect(protocolPlan('auto', null, false)).toEqual(['webrtc', 'hls']);
  });

  it('commence par HLS à distance, WebRTC restant en secours', () => {
    expect(protocolPlan('auto', null, true)).toEqual(['hls', 'webrtc']);
  });

  it('respecte un protocole choisi pour la caméra, même à distance', () => {
    expect(protocolPlan('webrtc', null, true)).toEqual(['webrtc', 'hls']);
    expect(protocolPlan('hls', null, false)).toEqual(['hls', 'webrtc']);
  });

  it("suit l'adresse de la page par défaut", () => {
    expect(window.location.hostname).toBe('localhost');
    expect(protocolPlan('auto', null)).toEqual(['webrtc', 'hls']);
  });
});
