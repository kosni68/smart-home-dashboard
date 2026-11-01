import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { buildTopicTree, diffLines, filterTopics, findNode, mergeExplorer, numericSeries, numericValue, tokenizeJson } from '@/lib/mqtt';
import { MqttExplorerPage } from '@/pages/MqttExplorerPage';
import type { ExplorerTopicsResponse, MessageSample, MqttStatus, TopicDetail, TopicSummary } from '@/types/api';
import { mockFetch, renderWithProviders } from './utils';

const now = new Date().toISOString();

const status: MqttStatus = {
  state: 'connected',
  broker: '192.168.1.171:1883',
  username: 'ha-mqtt',
  password_source: 'environment',
  detail: null,
  connected_since: now,
  last_connected_at: now,
  last_disconnected_at: null,
  last_error: null,
  last_error_at: null,
  reconnect_attempts: 0,
  next_retry_at: null,
  messages_received: 12,
  messages_dropped: 0,
  last_message_at: now,
  subscriptions: ['#', '$SYS/#'],
  bridge_connected: null,
};

function summary(topic: string, overrides: Partial<TopicSummary> = {}): TopicSummary {
  return {
    topic,
    rev: 1,
    first_seen: now,
    received_at: now,
    message_count: 1,
    retained: false,
    payload_kind: 'number',
    payload_size: 4,
    preview: '21.5',
    bound: false,
    ...overrides,
  };
}

function response(topics: TopicSummary[], overrides: Partial<ExplorerTopicsResponse> = {}): ExplorerTopicsResponse {
  return { status, listening_until: now, publish_enabled: false, rev: 10, full: true, total_recorded: 12, topics, ...overrides };
}

function sample(id: number, payload: string, overrides: Partial<MessageSample> = {}): MessageSample {
  return { id, received_at: now, retained: false, qos: 0, payload_kind: 'json', payload_size: payload.length, payload_preview: payload, truncated: false, ...overrides };
}

describe('arbre et données de l’explorateur MQTT', () => {
  it('regroupe les topics par niveau avec les compteurs du sous-arbre', () => {
    const tree = buildTopicTree([
      summary('zigbee2mqtt/salon', { message_count: 3, rev: 4 }),
      summary('zigbee2mqtt/bridge/state', { message_count: 1, rev: 2, preview: 'online', payload_kind: 'text' }),
      summary('zigbee2mqtt', { message_count: 2, rev: 7 }),
      summary('shellies/garage'),
      summary('zigbee2mqtt/cuisine 10'),
      summary('zigbee2mqtt/cuisine 9'),
    ]);
    expect(tree.children.map((c) => c.name)).toEqual(['shellies', 'zigbee2mqtt']);
    const z2m = findNode(tree, 'zigbee2mqtt')!;
    expect(z2m.topic?.message_count).toBe(2);
    expect(z2m.topicCount).toBe(5);
    expect(z2m.messageCount).toBe(8);
    expect(z2m.rev).toBe(7);
    expect(z2m.children.map((c) => c.name)).toEqual(['bridge', 'cuisine 9', 'cuisine 10', 'salon']);
    expect(findNode(tree, 'zigbee2mqtt/bridge/state')?.topic?.preview).toBe('online');
    expect(findNode(tree, 'zigbee2mqtt/absent')).toBeNull();
  });

  it('cherche dans le topic et dans la valeur', () => {
    const topics = [summary('maison/salon'), summary('maison/porte', { preview: '{"contact":false}', payload_kind: 'json' })];
    expect(filterTopics(topics, 'SALON').map((t) => t.topic)).toEqual(['maison/salon']);
    expect(filterTopics(topics, 'contact').map((t) => t.topic)).toEqual(['maison/porte']);
    expect(filterTopics(topics, '  ')).toHaveLength(2);
  });

  it('fusionne les mises à jour incrémentales et remplace une liste complète', () => {
    const first = mergeExplorer(undefined, response([summary('a'), summary('b')]));
    expect([...first.topics.keys()]).toEqual(['a', 'b']);
    const unchanged = mergeExplorer(first, response([], { full: false, rev: 11 }));
    expect(unchanged.topics).toBe(first.topics);
    expect(unchanged.rev).toBe(11);
    const delta = mergeExplorer(first, response([summary('b', { preview: '22', rev: 12 })], { full: false, rev: 12 }));
    expect(delta.topics.get('b')?.preview).toBe('22');
    expect(delta.topics.get('a')).toBeDefined();
    const reset = mergeExplorer(delta, response([summary('c')], { full: true }));
    expect([...reset.topics.keys()]).toEqual(['c']);
  });

  it('compare deux messages ligne à ligne', () => {
    const before = '{\n  "temperature": 21.5,\n  "battery": 90\n}';
    const after = '{\n  "temperature": 21.7,\n  "battery": 90\n}';
    expect(diffLines(before, after)).toEqual([
      { kind: 'same', text: '{' },
      { kind: 'removed', text: '  "temperature": 21.5,' },
      { kind: 'added', text: '  "temperature": 21.7,' },
      { kind: 'same', text: '  "battery": 90' },
      { kind: 'same', text: '}' },
    ]);
  });

  it('extrait les valeurs numériques pour le graphique, dans l’ordre chronologique', () => {
    expect(numericValue(sample(1, '21.5', { payload_kind: 'number' }), null)).toBe(21.5);
    expect(numericValue(sample(1, '{"params":{"temp":[{"tC":19}]}}'), 'params.temp.0.tC')).toBe(19);
    expect(numericValue(sample(1, '{"temp":"chaud"}'), 'temp')).toBeNull();
    expect(numericValue(sample(1, '{"temp":'), 'temp')).toBeNull();
    const history = [
      sample(3, '{"t":3}', { received_at: '2026-10-30T10:00:03Z' }),
      sample(2, '{"autre":1}', { received_at: '2026-10-30T10:00:02Z' }),
      sample(1, '{"t":1}', { received_at: '2026-10-30T10:00:01Z' }),
    ];
    expect(numericSeries(history, 't').map((p) => p.value)).toEqual([1, 3]);
  });

  it('découpe le JSON pour la coloration', () => {
    const tokens = tokenizeJson('{"on": true, "level": -2.5, "name": "salon"}');
    expect(tokens.filter((t) => t.kind !== 'plain')).toEqual([
      { kind: 'key', text: '"on"' },
      { kind: 'literal', text: 'true' },
      { kind: 'key', text: '"level"' },
      { kind: 'number', text: '-2.5' },
      { kind: 'key', text: '"name"' },
      { kind: 'string', text: '"salon"' },
    ]);
    expect(tokens.map((t) => t.text).join('')).toBe('{"on": true, "level": -2.5, "name": "salon"}');
  });
});

const salonDetail: TopicDetail = {
  topic: 'zigbee2mqtt/salon',
  first_seen: now,
  message_count: 2,
  last: {
    id: 9,
    topic: 'zigbee2mqtt/salon',
    received_at: now,
    retained: true,
    qos: 0,
    payload_kind: 'json',
    payload_size: 37,
    payload_preview: '{"battery":90,"temperature":21.7}',
    truncated: false,
    results: [{ binding_id: 'b1', device_id: 'd1', device_name: 'Capteur salon', status: 'ok', values: [{ kind: 'temperature', value: 21.7, unit: '°C', source_path: 'temperature' }], message: null, timestamp_source: 'reception' }],
    suggestions: [{ path: 'temperature', value: 21.7, suggested_kind: 'temperature' }],
  },
  history: [sample(9, '{"battery":90,"temperature":21.7}', { retained: true }), sample(4, '{"battery":90,"temperature":21.5}')],
};

const explorerTopics = [
  summary('zigbee2mqtt/salon', { payload_kind: 'json', preview: '{"battery":90,"temperature":21.7}', message_count: 2, retained: true, bound: true, rev: 9 }),
  summary('zigbee2mqtt/bridge/state', { payload_kind: 'text', preview: 'online', rev: 3 }),
];

describe('page Explorateur MQTT', () => {
  it('affiche l’arbre, le détail d’un topic et compare au message précédent', async () => {
    const fetch = mockFetch({
      'GET /mqtt/explorer/topics': response(explorerTopics),
      'PUT /mqtt/explorer/listen': { listening_until: now },
      'GET /mqtt/explorer/topic': salonDetail,
    });
    renderWithProviders(<MqttExplorerPage />);
    const root = await screen.findByRole('button', { name: /zigbee2mqtt\s*\(2 topics, 3 messages\)/ });
    expect(screen.getByText(/2 topics · 12 messages observés/)).toBeInTheDocument();
    expect(screen.getByRole('switch', { name: /Écouter tous les topics/ })).toBeChecked();
    await waitFor(() => expect(fetch.mock.calls.some(([url, init]) => String(url).endsWith('/mqtt/explorer/listen') && init?.body === '{"enabled":true}')).toBe(true));

    await userEvent.click(root);
    const salon = await screen.findByRole('button', { name: /salon\s*= \{"battery":90/ });
    expect(within(salon).getByRole('img', { name: 'lié à un équipement' })).toBeInTheDocument();
    await userEvent.click(salon);

    const value = await screen.findByRole('heading', { name: 'Valeur' });
    const section = value.closest('section')!;
    expect(section.querySelector('pre')?.textContent).toBe('{\n  "battery": 90,\n  "temperature": 21.7\n}');
    expect(screen.getByText(/2 derniers messages conservés sur 2/)).toBeInTheDocument();
    expect(screen.getByText('Capteur salon')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Effacer le message retenu/ })).toBeDisabled();
    expect(fetch.mock.calls.some(([url]) => String(url).includes('/mqtt/explorer/topic?topic=zigbee2mqtt%2Fsalon'))).toBe(true);

    await userEvent.click(within(section).getByRole('button', { name: /Comparer au précédent/ }));
    expect(within(section).getByText('retiré :', { exact: false }).parentElement).toHaveTextContent('"temperature": 21.5');
    expect(within(section).getByText('ajouté :', { exact: false }).parentElement).toHaveTextContent('"temperature": 21.7');

    // Le topic sélectionné est repris dans le formulaire de publication.
    expect(screen.getByRole('textbox', { name: 'Topic' })).toHaveValue('zigbee2mqtt/salon');
    expect(screen.getByText(/Publication désactivée/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Publier' })).toBeDisabled();
  });

  it('filtre l’arbre et publie un message', async () => {
    const fetch = mockFetch({
      'GET /mqtt/explorer/topics': response(explorerTopics, { publish_enabled: true }),
      'PUT /mqtt/explorer/listen': { listening_until: now },
      'GET /mqtt/explorer/topic': salonDetail,
      'POST /mqtt/publish': new Response(null, { status: 204 }),
    });
    renderWithProviders(<MqttExplorerPage />);
    await userEvent.type(await screen.findByRole('textbox', { name: /Rechercher/ }), 'online');
    expect(await screen.findByRole('button', { name: /state\s*= online/ })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /salon\s*=/ })).not.toBeInTheDocument();

    await userEvent.type(screen.getByRole('textbox', { name: 'Topic' }), 'zigbee2mqtt/salon/set');
    await userEvent.type(screen.getByRole('textbox', { name: 'Payload' }), '{{"state":"ON"}');
    await userEvent.click(screen.getByRole('switch', { name: /Retenu/ }));
    await userEvent.click(screen.getByRole('button', { name: 'Publier' }));
    await waitFor(() => {
      const call = fetch.mock.calls.find(([url, init]) => String(url).endsWith('/mqtt/publish') && init?.method === 'POST');
      expect(JSON.parse(String(call?.[1]?.body))).toEqual({ topic: 'zigbee2mqtt/salon/set', payload: '{"state":"ON"}', qos: 0, retain: true });
    });
    expect(await screen.findByText('Message publié')).toBeInTheDocument();
  });

  it('arrête l’écoute de tous les topics à la demande', async () => {
    const fetch = mockFetch({
      'GET /mqtt/explorer/topics': response([]),
      'PUT /mqtt/explorer/listen': { listening_until: null },
    });
    renderWithProviders(<MqttExplorerPage />);
    expect(await screen.findByText('Aucun topic observé pour le moment.')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('switch', { name: /Écouter tous les topics/ }));
    await waitFor(() => expect(fetch.mock.calls.some(([, init]) => init?.method === 'PUT' && init.body === '{"enabled":false}')).toBe(true));
  });

  it('reste réservée aux administrateurs', () => {
    const fetch = mockFetch({});
    renderWithProviders(<MqttExplorerPage />, { role: 'viewer' });
    expect(screen.getByRole('heading', { name: 'Explorateur MQTT' })).toBeInTheDocument();
    expect(fetch).not.toHaveBeenCalled();
  });
});
