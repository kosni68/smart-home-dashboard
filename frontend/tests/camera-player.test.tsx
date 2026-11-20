import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterAll, afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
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

// Événements de pointeur, absents de jsdom.
class FakePointerEvent extends MouseEvent {
  pointerId: number;
  pointerType: string;
  constructor(type: string, init: PointerEventInit = {}) {
    super(type, init);
    this.pointerId = init.pointerId ?? 1;
    this.pointerType = init.pointerType ?? 'mouse';
  }
}

describe('CameraPlayer : zoom en plein écran', () => {
  beforeEach(() => {
    // Lecteur de 1600×900 en plein écran (jsdom ne calcule aucune mise en page).
    vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(1600);
    vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(900);
    vi.stubGlobal('PointerEvent', FakePointerEvent);
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  const layer = () => screen.getByTestId('camera-zoom');
  const player = () => layer().parentElement!;

  async function fullscreenMain(props: Partial<Parameters<typeof CameraPlayer>[0]> = {}) {
    render(<CameraPlayer camera={camera} {...props} />);
    await waitFor(() => expect(sessions).toHaveLength(1));
    await firstImage(sessions[0]!);
    await userEvent.click(screen.getByRole('button', { name: 'Plein écran' }));
  }

  it("n'est proposé qu'en plein écran", async () => {
    render(<CameraPlayer camera={camera} />);
    await waitFor(() => expect(sessions).toHaveLength(1));
    await firstImage(sessions[0]!);

    expect(screen.queryByRole('button', { name: 'Zoom avant' })).not.toBeInTheDocument();
    fireEvent.wheel(player(), { deltaY: -100, clientX: 400, clientY: 300 });
    expect(layer().style.transform).toBe('');
  });

  it("agrandit l'image avec les boutons puis lui rend sa taille", async () => {
    await fullscreenMain();
    expect(screen.getByRole('button', { name: 'Zoom arrière' })).toBeDisabled();

    await userEvent.click(screen.getByRole('button', { name: 'Zoom avant' }));
    // Zoom ×1,5 centré sur le milieu du lecteur.
    expect(layer().style.transform).toBe('translate(-400px, -225px) scale(1.5)');
    expect(screen.getByRole('button', { name: 'Zoom arrière' })).toBeEnabled();

    await userEvent.click(screen.getByRole('button', { name: 'Zoom ×1,5 : revenir à la taille normale' }));
    expect(layer().style.transform).toBe('');
    expect(screen.queryByRole('button', { name: /revenir à la taille normale/ })).not.toBeInTheDocument();
  });

  it('zoome sous le curseur à la molette et se déplace en glissant', async () => {
    await fullscreenMain();

    fireEvent.wheel(player(), { deltaY: -300, clientX: 400, clientY: 300 });
    // Zoom ×1,49 par cran au plus, centré sur le curseur.
    const scale = Math.exp(0.4);
    expect(layer().style.transform).toBe(`translate(${400 - 400 * scale}px, ${300 - 300 * scale}px) scale(${scale})`);

    // Glisser vers la droite et le bas, au-delà du bord : l'image s'arrête au bord du cadre.
    fireEvent.pointerDown(player(), { pointerId: 1, clientX: 800, clientY: 450, button: 0 });
    expect(player()).toHaveClass('cursor-grabbing');
    fireEvent.pointerMove(player(), { pointerId: 1, clientX: 1500, clientY: 800 });
    fireEvent.pointerUp(player(), { pointerId: 1, clientX: 1500, clientY: 800 });
    expect(layer().style.transform).toBe(`translate(0px, 0px) scale(${scale})`);
    expect(player()).toHaveClass('cursor-grab');
  });

  it('pincer à deux doigts zoome entre les doigts', async () => {
    await fullscreenMain();

    fireEvent.pointerDown(player(), { pointerId: 1, pointerType: 'touch', clientX: 700, clientY: 450 });
    fireEvent.pointerDown(player(), { pointerId: 2, pointerType: 'touch', clientX: 900, clientY: 450 });
    fireEvent.pointerMove(player(), { pointerId: 2, pointerType: 'touch', clientX: 1100, clientY: 450 });
    // Écart doublé (200 → 400 px), milieu passé de 800 à 900 px.
    expect(layer().style.transform).toBe('translate(-700px, -450px) scale(2)');
  });

  it('double-clic : agrandit à cet endroit, puis rend sa taille à l’image', async () => {
    await fullscreenMain();

    fireEvent.doubleClick(player(), { clientX: 400, clientY: 300 });
    expect(layer().style.transform).toBe('translate(-600px, -450px) scale(2.5)');
    fireEvent.doubleClick(player(), { clientX: 400, clientY: 300 });
    expect(layer().style.transform).toBe('');
  });

  it('touches + et 0 au clavier', async () => {
    await fullscreenMain();

    await userEvent.keyboard('+');
    expect(layer().style.transform).toContain('scale(1.5)');
    await userEvent.keyboard('0');
    expect(layer().style.transform).toBe('');
  });

  it('rend sa taille à l’image en quittant le plein écran', async () => {
    await fullscreenMain();
    await userEvent.click(screen.getByRole('button', { name: 'Zoom avant' }));
    expect(layer().style.transform).not.toBe('');

    await userEvent.click(screen.getByRole('button', { name: 'Quitter le plein écran' }));
    expect(layer().style.transform).toBe('');
    expect(screen.queryByRole('button', { name: 'Zoom avant' })).not.toBeInTheDocument();
  });

  it('laisse le son du babyphone actif pendant le zoom', async () => {
    await fullscreenMain({ sound: true, onSoundChange: () => undefined });
    const video = sessions[0]!.video;
    await waitFor(() => expect(video.muted).toBe(false));

    await userEvent.click(screen.getByRole('button', { name: 'Zoom avant' }));
    fireEvent.wheel(player(), { deltaY: -100, clientX: 400, clientY: 300 });
    expect(video.muted).toBe(false);
    expect(sessions).toHaveLength(1);
    expect(sessions[0]!.closed).toBe(false);
  });
});
