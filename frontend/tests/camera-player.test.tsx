import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { CameraPlayer } from '@/features/cameras/CameraPlayer';
import type * as StreamModule from '@/features/cameras/stream';
import type { CameraView } from '@/types/api';

type FakeSession = { path: string; video: HTMLVideoElement; close: () => void; closed: boolean; fail: (reason: string) => void };

const sessions: FakeSession[] = [];

vi.mock('@/features/cameras/stream', async (importOriginal) => {
  const actual = await importOriginal<typeof StreamModule>();
  return {
    ...actual,
    protocolPlan: () => ['webrtc'],
    startWebrtc: async (path: string, video: HTMLVideoElement, onFailure: (reason: string) => void) => {
      const session: FakeSession = {
        path,
        video,
        closed: false,
        close: () => {
          session.closed = true;
        },
        fail: onFailure,
      };
      sessions.push(session);
      return session;
    },
  };
});

const camera = {
  id: 'cam-1',
  name: 'Caméra IP',
  location: null,
  enabled: true,
  protocol: 'auto',
  path_name: 'cam-1',
  sub_path_name: 'cam-1-sub',
  status: { state: 'online', tracks: ['H265', 'G711'] },
} as unknown as CameraView;

// Pile du plein écran, comme dans le navigateur (le kiosque et le lecteur peuvent s'empiler).
const fullscreenStack: Element[] = [];
const changeFullscreen = () => document.dispatchEvent(new Event('fullscreenchange'));
Object.defineProperty(document, 'fullscreenElement', { configurable: true, get: () => fullscreenStack.at(-1) ?? null });
Object.assign(Element.prototype, {
  requestFullscreen(this: Element) {
    fullscreenStack.push(this);
    changeFullscreen();
    return Promise.resolve();
  },
});
Object.assign(document, {
  exitFullscreen() {
    fullscreenStack.pop();
    changeFullscreen();
    return Promise.resolve();
  },
});

afterAll(() => {
  Reflect.deleteProperty(Element.prototype, 'requestFullscreen');
  Reflect.deleteProperty(document, 'exitFullscreen');
  Reflect.deleteProperty(document, 'fullscreenElement');
});

beforeEach(() => {
  sessions.length = 0;
  fullscreenStack.length = 0;
  vi.spyOn(HTMLMediaElement.prototype, 'play').mockResolvedValue(undefined);
});

async function firstImage(session: FakeSession) {
  await act(async () => {
    fireEvent.playing(session.video);
  });
}

async function playingSubstream() {
  render(<CameraPlayer camera={camera} useSubstream />);
  await waitFor(() => expect(sessions).toHaveLength(1));
  const sub = sessions[0]!;
  expect(sub.path).toBe('cam-1-sub');
  await firstImage(sub);
  expect(screen.getByText('En direct · WebRTC')).toBeInTheDocument();
  return sub;
}

describe('CameraPlayer en plein écran', () => {
  it('passe au flux principal sans couper le sous-flux avant la première image', async () => {
    const sub = await playingSubstream();

    await userEvent.click(screen.getByRole('button', { name: 'Plein écran' }));
    await waitFor(() => expect(sessions).toHaveLength(2));
    const main = sessions[1]!;
    expect(main.path).toBe('cam-1');
    expect(main.video).not.toBe(sub.video);
    // Le sous-flux reste affiché pendant la connexion au flux principal.
    expect(sub.closed).toBe(false);
    expect(main.video).toHaveClass('opacity-0');
    expect(screen.getByText('Passage au flux principal…')).toBeInTheDocument();

    await firstImage(main);
    expect(sub.closed).toBe(true);
    expect(main.video).not.toHaveClass('opacity-0');
    expect(sub.video).toHaveClass('opacity-0');
    expect(screen.getByText('En direct · WebRTC')).toBeInTheDocument();

    // En quittant le plein écran, retour au sous-flux, là aussi sans coupure.
    await userEvent.click(screen.getByRole('button', { name: 'Quitter le plein écran' }));
    await waitFor(() => expect(sessions).toHaveLength(3));
    const back = sessions[2]!;
    expect(back.path).toBe('cam-1-sub');
    expect(screen.getByText('Retour au sous-flux…')).toBeInTheDocument();
    expect(main.closed).toBe(false);
    await firstImage(back);
    expect(main.closed).toBe(true);
    expect(screen.getByRole('button', { name: 'Plein écran' })).toBeInTheDocument();
  });

  it('garde le sous-flux affiché si le flux principal ne démarre pas', async () => {
    const sub = await playingSubstream();

    await userEvent.click(screen.getByRole('button', { name: 'Plein écran' }));
    await waitFor(() => expect(sessions).toHaveLength(2));
    await act(async () => {
      sessions[1]!.fail('connexion WebRTC interrompue');
    });

    expect(sessions[1]!.closed).toBe(true);
    expect(sub.closed).toBe(false);
    expect(sub.video).not.toHaveClass('opacity-0');
    expect(screen.getByText('Flux principal indisponible : sous-flux affiché')).toBeInTheDocument();
    expect(screen.getByText('En direct · WebRTC')).toBeInTheDocument();
  });

  it('agrandit le lecteur sans quitter le plein écran du kiosque', async () => {
    fullscreenStack.push(document.documentElement);
    await playingSubstream();

    await userEvent.click(screen.getByRole('button', { name: 'Plein écran' }));
    expect(fullscreenStack).toHaveLength(2);
    expect(fullscreenStack[0]).toBe(document.documentElement);
    await waitFor(() => expect(sessions).toHaveLength(2));
    expect(sessions[1]!.path).toBe('cam-1');

    await userEvent.click(screen.getByRole('button', { name: 'Quitter le plein écran' }));
    expect(fullscreenStack).toEqual([document.documentElement]);
  });

  it('ne se reconnecte pas quand le flux principal est déjà lu', async () => {
    render(<CameraPlayer camera={camera} />);
    await waitFor(() => expect(sessions).toHaveLength(1));
    expect(sessions[0]!.path).toBe('cam-1');
    await firstImage(sessions[0]!);

    await userEvent.click(screen.getByRole('button', { name: 'Plein écran' }));
    expect(screen.getByRole('button', { name: 'Quitter le plein écran' })).toBeInTheDocument();
    expect(sessions).toHaveLength(1);
    expect(sessions[0]!.closed).toBe(false);
  });

  it('signale la perte du flux en lecture et programme une reconnexion', async () => {
    const sub = await playingSubstream();

    await act(async () => {
      sub.fail('connexion WebRTC interrompue');
    });

    expect(sub.closed).toBe(true);
    expect(screen.getByText('Flux perdu')).toBeInTheDocument();
    expect(screen.getByText('Nouvelle tentative automatique dans 3 s')).toBeInTheDocument();
  });
});
