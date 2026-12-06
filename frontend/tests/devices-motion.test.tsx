import { render } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { GateVisual, gateOpenFraction } from '@/features/devices/GateControls';
import { ShutterVisual } from '@/features/devices/ShutterControls';
import { SwitchGlyph } from '@/features/devices/SwitchControls';
import type { PhysicalState, ShutterView } from '@/types/api';

const now = new Date().toISOString();
const reported = (state: PhysicalState | null) => (state ? { device_id: 'g', state, position: null, reported_at: now } : null);

const shutter = (state: PhysicalState, position: number | null): ShutterView => ({
  id: 's1',
  name: 'Volet salon',
  room_id: 'r1',
  enabled: true,
  capabilities: { open: true, close: true, stop: true, position: position !== null },
  transport: 'mqtt',
  configured: true,
  has_feedback: true,
  missing: [],
  connection: null,
  state: { device_id: 's1', state, position, reported_at: now },
  last_command: null,
  pending_command: null,
});

describe('porte de garage et portail animés', () => {
  it("place l'ouvrant selon l'état rapporté, à mi-course quand la position est inconnue", () => {
    expect(['closed', 'open', 'opening', 'closing', 'stopped', null].map((s) => gateOpenFraction(s as PhysicalState | null))).toEqual([0, 1, 0.5, 0.5, 0.5, null]);
  });

  it('remonte le tablier de la porte de garage et fait défiler ses panneaux pendant la course', () => {
    const { container, rerender } = render(<GateVisual gate={{ kind: 'garage_door', state: reported('closed') }} />);
    const door = () => container.querySelector<HTMLElement>('.garage-door')!;
    expect(door().style.height).toBe('100%');
    rerender(<GateVisual gate={{ kind: 'garage_door', state: reported('open') }} />);
    expect(door().style.height).toBe('8%');
    rerender(<GateVisual gate={{ kind: 'garage_door', state: reported('opening') }} />);
    expect(door()).toHaveClass('gate-opening');
    rerender(<GateVisual gate={{ kind: 'garage_door', state: null }} />);
    expect(container.textContent).toBe('?');
  });

  it('fait pivoter les vantaux du portail en sens opposés', () => {
    const { container } = render(<GateVisual gate={{ kind: 'gate', state: reported('open') }} />);
    const [left, right] = container.querySelectorAll<HTMLElement>('.gate-leaf');
    expect(left!.style.getPropertyValue('--leaf')).toBe('68deg');
    expect(right!.style.getPropertyValue('--leaf')).toBe('-68deg');
  });
});

describe('volet et prise animés', () => {
  it('fait défiler les lames du volet dans le sens de la course', () => {
    const { container, rerender } = render(<ShutterVisual shutter={shutter('closing', 40)} />);
    expect(container.querySelector('.shutter-apron')).toHaveClass('shutter-closing');
    rerender(<ShutterVisual shutter={shutter('stopped', 40)} />);
    expect(container.querySelector('.shutter-apron')).not.toHaveClass('shutter-closing');
    // Sans position connue, une flèche indique le sens de la course.
    rerender(<ShutterVisual shutter={shutter('opening', null)} />);
    expect(container.textContent).toContain('↑');
  });

  it("allume le halo d'une prise et rebondit à chaque changement d'état", () => {
    const { container, rerender } = render(<SwitchGlyph on={false} />);
    const glyph = () => container.querySelector('.device-glyph')!;
    expect(glyph()).not.toHaveClass('device-on');
    expect(glyph()).not.toHaveClass('device-pop');
    rerender(<SwitchGlyph on />);
    expect(glyph()).toHaveClass('device-on');
    expect(glyph()).toHaveClass('device-pop');
  });
});
