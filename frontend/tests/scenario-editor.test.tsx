import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import {
  actionAt,
  countActions,
  edgeTaken,
  errorNode,
  insertAction,
  layoutFlow,
  moveAction,
  removeAction,
  traceRun,
  updateAction,
} from '@/features/automations/flow';
import { describeAction } from '@/features/automations/scenario';
import { AutomationsPage } from '@/pages/AutomationsPage';
import type { Action, AutomationDefinition, AutomationRule, AutomationRun } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

const log = (message: string): Action => ({ type: 'log_event', message });

const branching: AutomationDefinition = {
  trigger: { type: 'interval', minutes: 10 },
  conditions: [],
  actions: [
    { type: 'if', conditions: [{ type: 'house_mode', modes: ['away'] }], then: [log('absents')], else: [] },
    { type: 'notify', severity: 'warning', message: 'Fin' },
  ],
};

function rule(definition: AutomationDefinition): AutomationRule {
  return {
    id: 'r1',
    name: 'Présence',
    description: null,
    enabled: true,
    definition,
    min_interval_seconds: 600,
    last_run_at: null,
    created_at: '2026-10-31T10:00:00Z',
    updated_at: '2026-10-31T10:00:00Z',
  };
}

function run(result: unknown, status: AutomationRun['status'] = 'success'): AutomationRun {
  return { id: 1, rule_id: 'r1', started_at: new Date().toISOString(), finished_at: null, status, trigger_info: null, result, error: null };
}

describe('graphe des scénarios', () => {
  it('modifie les actions imbriquées sans toucher à l’original', () => {
    const inserted = insertAction(branching.actions, { list: [0, 'else'], index: 0 }, { type: 'delay', seconds: 30 });
    expect(actionAt(inserted, [0, 'else', 0])).toEqual({ type: 'delay', seconds: 30 });
    expect(branching.actions[0]).toMatchObject({ else: [] });
    expect(countActions(inserted)).toBe(4);

    const updated = updateAction(inserted, [0, 'then', 0], log('partis'));
    expect(actionAt(updated, [0, 'then', 0])).toEqual(log('partis'));
    expect(actionAt(removeAction(updated, [0, 'then', 0]), [0, 'then', 0])).toBeUndefined();

    const moved = moveAction(updated, [0], 1);
    expect(moved.map((a) => a.type)).toEqual(['notify', 'if']);
    expect(moveAction(updated, [1], 1)).toEqual(updated);
  });

  it('dispose les branches « oui » et « non » puis les rejoint', () => {
    const layout = layoutFlow(branching);
    const byId = new Map(layout.nodes.map((n) => [n.id, n]));
    const branch = byId.get('a:0')!;
    const yes = byId.get('a:0.then.0')!;
    const emptyNo = byId.get('add:0.else')!;
    const after = byId.get('a:1')!;
    expect(yes.y).toBe(branch.y);
    expect(emptyNo.y).toBeGreaterThan(branch.y);
    expect(after.x).toBeGreaterThan(yes.x);
    // Les deux branches rejoignent l'étape suivante.
    expect(layout.edges.filter((e) => e.target === 'a:1').map((e) => e.source)).toEqual(['a:0.then.0', 'add:0.else']);
    // Un « + » par liaison, sauf vers un emplacement d'ajout identique.
    const inserts = layout.edges.flatMap((e) => (e.insert ? [`${e.insert.at.list.join('.')}#${e.insert.at.index}`] : []));
    expect(inserts).toEqual(['#0', '0.then#0', '0.then#1']);
    expect(byId.get('end')).toMatchObject({ kind: 'add', at: { list: [], index: 2 } });
  });

  it('rattache les erreurs de validation aux étapes', () => {
    expect(errorNode('definition.trigger.device_id')).toBe('trigger');
    expect(errorNode('definition.conditions.1.value')).toBe('conditions');
    expect(errorNode('definition.actions.0.then.1.message')).toBe('a:0.then.1');
    expect(errorNode('definition.actions.2.conditions.0.modes')).toBe('a:2');
    expect(errorNode('definition.actions.0.else')).toBe('a:0');
    expect(errorNode('definition.actions')).toBeNull();
    expect(errorNode('name')).toBeNull();
  });

  it('retrace la dernière exécution, branche suivie comprise', () => {
    const trace = traceRun(
      branching,
      run({ conditions: [], actions: [{ action: 'if', status: 'ok', branch: 'then', actions: [{ action: 'log_event', status: 'ok' }] }, { action: 'notify', status: 'failed' }] }),
    )!;
    expect(Object.fromEntries(trace.states)).toEqual({ trigger: 'ok', 'a:0': 'ok', 'a:0.then.0': 'ok', 'a:1': 'failed' });
    const layout = layoutFlow(branching);
    const taken = layout.edges.filter((e) => edgeTaken(e, trace)).map((e) => e.id);
    expect(taken).toEqual(['trigger:out->a:0', 'a:0:then->a:0.then.0', 'a:0.then.0:out->a:1']);
    // Définition modifiée depuis : le parcours s'arrête au premier écart.
    const changed = traceRun({ ...branching, actions: [log('autre')] }, run({ actions: [{ action: 'if', status: 'ok', branch: 'else', actions: [] }] }))!;
    expect([...changed.states.keys()]).toEqual(['trigger']);
    expect(describeAction(branching.actions[0]!, [])).toBe('Mode « Absent »');
  });
});

describe('éditeur visuel', () => {
  function page(routes: Record<string, unknown> = {}) {
    let created: unknown = null;
    mockFetch({
      '/automations': [],
      'POST /automations': (init?: RequestInit) => {
        created = JSON.parse(String(init?.body));
        return { id: 'r1' };
      },
      '/automations/runs': [],
      '/automations/emergency-stop': { active: false },
      '/devices': [],
      '/cameras': [],
      ...routes,
    });
    renderWithProviders(<AutomationsPage />);
    return () => created;
  }

  it('crée un scénario avec une branche « Si / Sinon »', async () => {
    const created = page();
    await userEvent.click(await screen.findByRole('button', { name: /nouveau scénario/i }));
    const dialog = screen.getByRole('dialog');
    await userEvent.type(within(dialog).getByLabelText('Nom'), 'Présence');

    await userEvent.click(within(dialog).getByRole('button', { name: 'Insérer une étape en position 1' }));
    await userEvent.click(within(dialog).getByRole('button', { name: /^Si \/ Sinon/ }));
    expect(within(dialog).getByRole('button', { name: 'Si / Sinon : Aucune condition' })).toHaveAttribute('aria-pressed', 'true');
    await userEvent.click(within(dialog).getByRole('button', { name: '+ Mode de la maison' }));

    await userEvent.click(within(dialog).getByRole('button', { name: 'Insérer une étape dans « oui » de l’étape 1' }));
    await userEvent.click(within(dialog).getByRole('button', { name: /^Journal/ }));
    expect(within(dialog).getByText('Branche « oui » de l’étape 1')).toBeInTheDocument();
    await userEvent.type(within(dialog).getByLabelText('Message'), 'absents');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Insérer une étape dans « non » de l’étape 1' }));
    await userEvent.click(within(dialog).getByRole('button', { name: /^Délai/ }));

    // Réordonnancement : la notification passe avant la branche, puis revient.
    await userEvent.click(within(dialog).getByRole('button', { name: /^Notification :/ }));
    await userEvent.click(within(dialog).getByRole('button', { name: 'Déplacer avant' }));
    expect(within(dialog).getByRole('button', { name: 'Déplacer avant' })).toBeDisabled();
    await userEvent.click(within(dialog).getByRole('button', { name: 'Déplacer après' }));
    await userEvent.type(within(dialog).getByLabelText('Message'), 'Contrôle fait');

    await userEvent.click(within(dialog).getByRole('button', { name: 'Enregistrer' }));
    await waitFor(() =>
      expect(created()).toMatchObject({
        name: 'Présence',
        definition: {
          trigger: { type: 'interval', minutes: 60 },
          conditions: [],
          actions: [
            { type: 'if', conditions: [{ type: 'house_mode', modes: ['away', 'vacation'] }], then: [{ type: 'log_event', message: 'absents' }], else: [{ type: 'delay', seconds: 60 }] },
            { type: 'notify', message: 'Contrôle fait' },
          ],
        },
      }),
    );
  });

  it('supprime une étape et ses branches', async () => {
    page({ '/automations': [rule(branching)] });
    await userEvent.click(await screen.findByRole('button', { name: 'Modifier' }));
    const dialog = screen.getByRole('dialog');
    await userEvent.click(within(dialog).getByRole('button', { name: /^Si \/ Sinon :/ }));
    expect(within(dialog).getByText(/retire aussi ses branches/)).toBeInTheDocument();
    await userEvent.click(within(dialog).getByRole('button', { name: 'Supprimer l’étape' }));
    expect(within(dialog).queryByRole('button', { name: /^Journal :/ })).not.toBeInTheDocument();
    expect(within(dialog).getByText('Aucune étape choisie')).toBeInTheDocument();
  });

  it('signale les étapes à corriger après validation', async () => {
    page({
      'POST /automations/validate': {
        valid: false,
        errors: [
          { field: 'definition.actions.0.then.0.message', message: 'message de 1 à 500 caractères' },
          { field: 'definition.actions', message: 'durée cumulée des délais limitée à 1 heure' },
        ],
      },
      '/automations': [rule(branching)],
    });
    await userEvent.click(await screen.findByRole('button', { name: 'Modifier' }));
    const dialog = screen.getByRole('dialog');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Valider' }));
    expect(await within(dialog).findByText('2 points à corriger (étapes en rouge).')).toBeInTheDocument();
    expect(within(dialog).getByText('Étapes : durée cumulée des délais limitée à 1 heure')).toBeInTheDocument();
    const node = within(dialog).getByRole('button', { name: /^Journal : absents — à corriger/ });
    await userEvent.click(node);
    expect(within(dialog).getByText('message de 1 à 500 caractères')).toBeInTheDocument();
    // Une modification efface le contrôle devenu caduc.
    await userEvent.type(within(dialog).getByLabelText('Message'), ' !');
    expect(within(dialog).queryByText(/points à corriger/)).not.toBeInTheDocument();
  });

  it('affiche le parcours de la dernière exécution', async () => {
    page({
      '/automations': [rule(branching)],
      '/automations/runs': [run({ conditions: [], actions: [{ action: 'if', status: 'ok', branch: 'else', conditions: [{ ok: false }], actions: [] }, { action: 'notify', status: 'ok' }] })],
    });
    await userEvent.click(await screen.findByRole('button', { name: 'Modifier' }));
    const dialog = screen.getByRole('dialog');
    expect(await within(dialog).findByRole('button', { name: /^Notification : Fin \(exécuté\)/ })).toBeInTheDocument();
    expect(within(dialog).getByRole('button', { name: /^Journal : absents$/ })).toBeInTheDocument();
    await userEvent.click(within(dialog).getByRole('switch', { name: 'Parcours' }));
    expect(within(dialog).getByRole('button', { name: /^Notification : Fin$/ })).toBeInTheDocument();
  });

  it('présente chaque scénario sous forme de graphe miniature', async () => {
    page({ '/automations': [rule(branching)] });
    expect(await screen.findByRole('img', { name: 'Graphe : Déclencheur → Si / Sinon → Journal → Notification' })).toBeInTheDocument();
    expect(screen.getByText(/3 étape\(s\) avec branches/)).toBeInTheDocument();
  });
});
