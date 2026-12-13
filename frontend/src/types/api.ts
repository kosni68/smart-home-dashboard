// Types de l'API, alignés sur les structures sérialisées par le backend Rust.

export type Uuid = string;
export type IsoDate = string;

export type Role = 'admin' | 'viewer';

export interface AuthUser {
  id: Uuid;
  username: string;
  role: Role;
}

export interface MeResponse {
  user: AuthUser | null;
  anonymous_read: boolean;
  setup_required: boolean;
  version: string;
  /** Mot de passe accepté, code de double authentification attendu. */
  totp_challenge?: string;
}

export interface TotpStatus {
  enabled: boolean;
  recovery_codes_left: number;
}

export interface TotpSetup {
  /** Secret en base32, pour une saisie manuelle dans l'application. */
  secret: string;
  otpauth_uri: string;
  /** QR code de `otpauth_uri` (document SVG). */
  qr_svg: string;
}

export interface FieldError {
  field: string;
  message: string;
}

export interface Page<T> {
  items: T[];
  limit: number;
  offset: number;
  has_more: boolean;
}

// --- Capteurs ---------------------------------------------------------------

export type TsSource = 'payload' | 'reception' | 'retained_undated';
export type Freshness = 'fresh' | 'stale' | 'offline' | 'no_data' | 'undated';
export type SensorHealth = 'ok' | 'stale' | 'offline' | 'no_data' | 'invalid' | 'disabled';

export interface Reading {
  kind: string;
  value: number;
  unit: string;
  ts: IsoDate;
  ts_source: TsSource;
  received_at: IsoDate;
  binding_id: Uuid | null;
  topic: string | null;
  label?: string | null;
  age_seconds?: number;
  freshness?: Freshness;
}

export interface BindingView {
  id: Uuid;
  topic: string;
  filter: string;
  include_subtopics: boolean;
  enabled: boolean;
  decoder_format: string | null;
  decoder_error: string | null;
  stale_after_seconds: number;
  offline_after_seconds: number;
  message_count: number;
  valid_count: number;
  ignored_count: number;
  error_count: number;
  last_message_at: IsoDate | null;
  last_topic: string | null;
  last_valid_at: IsoDate | null;
  last_error: string | null;
  last_error_at: IsoDate | null;
  last_ignored_reason: string | null;
}

export interface SensorView {
  device_id: Uuid;
  name: string;
  device_kind: string;
  room_id: Uuid | null;
  room_name: string | null;
  enabled: boolean;
  health: SensorHealth;
  freshness: Freshness;
  last_update: IsoDate | null;
  age_seconds: number | null;
  stale_after_seconds: number;
  offline_after_seconds: number;
  monitoring_since: IsoDate;
  readings: Reading[];
  bindings: BindingView[];
}

export interface KindInfo {
  key: string;
  label: string;
  unit: string;
  min: number;
  max: number;
}

export interface HistoryPoint {
  ts: IsoDate;
  avg: number;
  min: number;
  max: number;
  count: number;
}

export interface HistorySeries {
  device_id: Uuid;
  unit: string | null;
  points: HistoryPoint[];
}

export interface HistoryResponse {
  kind: string;
  from: IsoDate;
  to: IsoDate;
  bucket_seconds: number;
  source: 'raw' | 'hourly';
  series: HistorySeries[];
}

export interface Extremes {
  device_id: Uuid;
  min: number;
  min_ts: IsoDate;
  max: number;
  max_ts: IsoDate;
  count: number;
}

export interface ExtremesResponse {
  kind: string;
  from: IsoDate;
  to: IsoDate;
  items: Extremes[];
}

// --- Confort et aération -------------------------------------------------------

export interface AirState {
  temperature: number;
  humidity: number | null;
  absolute_humidity: number | null;
  dew_point: number | null;
}

export type Verdict = 'open' | 'brief' | 'closed' | 'neutral';

export interface Advice {
  verdict: Verdict;
  summary: string;
  pros: string[];
  cons: string[];
}

export interface RoomAdvice {
  device_id: Uuid;
  name: string;
  room_name: string | null;
  indoor: AirState;
  advice: Advice;
}

export interface ComfortSettings {
  temperature_min: number;
  temperature_max: number;
  humidity_min: number;
  humidity_max: number;
  /** Plage du résumé de nuit (« HH:MM », heure locale). */
  night_start: string;
  night_end: string;
}

export interface ComfortReport {
  settings: ComfortSettings;
  outdoor: { source: 'sensor' | 'weather'; air: AirState; raining: boolean; wind_gusts: number | null } | null;
  rooms: RoomAdvice[];
  reason: string | null;
}

/** Statistiques pondérées par la durée ; les seuils sont ceux de la plage de confort. */
export interface SeriesStats {
  min: number;
  max: number;
  avg: number;
  below_seconds: number;
  above_seconds: number;
  covered_seconds: number;
  samples: number;
}

export type RiskLevel = 'low' | 'moderate' | 'high';

export interface MoldRisk {
  /** `null` : données insuffisantes. */
  level: RiskLevel | null;
  avg_humidity_7d: number | null;
  humid_hours_7d: number | null;
  observed_hours_7d: number;
  /** Humidité relative estimée sur un pont thermique. */
  cold_spot_humidity: number | null;
  reasons: string[];
}

export interface RoomInsight {
  device_id: Uuid;
  name: string;
  room_name: string | null;
  night: { temperature: SeriesStats | null; humidity: SeriesStats | null };
  mold: MoldRisk;
}

export interface ComfortInsights {
  settings: ComfortSettings;
  night: { from: IsoDate; to: IsoDate };
  rooms: RoomInsight[];
}

// --- MQTT -------------------------------------------------------------------

export type MqttState = 'disabled' | 'not_configured' | 'connecting' | 'connected' | 'disconnected' | 'auth_failed';
export type PasswordSource = 'none' | 'environment' | 'interface' | 'generated';

export interface MqttStatus {
  state: MqttState;
  broker: string | null;
  username: string | null;
  password_source: PasswordSource;
  detail: string | null;
  connected_since: IsoDate | null;
  last_connected_at: IsoDate | null;
  last_disconnected_at: IsoDate | null;
  last_error: string | null;
  last_error_at: IsoDate | null;
  reconnect_attempts: number;
  next_retry_at: IsoDate | null;
  messages_received: number;
  messages_dropped: number;
  last_message_at: IsoDate | null;
  subscriptions: string[];
  /** Mode mixte : pont vers le broker externe connecté (null : état inconnu). */
  bridge_connected: boolean | null;
}

/** Compte d'un module sur le broker intégré (mot de passe jamais renvoyé). */
export interface BrokerAccount {
  username: string;
  created_at: IsoDate;
  updated_at: IsoDate;
}

export type DecoderConfig =
  | { format: 'auto'; kind?: string | null }
  | {
      format: 'number';
      kind: string;
      unit?: string | null;
      scale?: number | null;
      offset?: number | null;
      min?: number | null;
      max?: number | null;
    }
  | { format: 'json'; fields: FieldMapping[]; timestamp_path?: string | null }
  | { format: 'ignore' };

export interface FieldMapping {
  path: string;
  kind: string;
  unit?: string | null;
  scale?: number | null;
  offset?: number | null;
  min?: number | null;
  max?: number | null;
  optional?: boolean;
}

export interface DecodedValue {
  kind: string;
  value: number;
  unit: string;
  source_path: string | null;
}

export interface FieldSuggestion {
  path: string;
  value: number;
  suggested_kind: string | null;
}

export type PayloadKind = 'empty' | 'number' | 'json' | 'text' | 'binary';

export interface BindingResult {
  binding_id: Uuid;
  device_id: Uuid;
  device_name: string;
  status: 'ok' | 'ignored' | 'error';
  values: DecodedValue[];
  message: string | null;
  timestamp_source: TsSource | null;
}

export interface DiagnosticEntry {
  id: number;
  topic: string;
  received_at: IsoDate;
  retained: boolean;
  qos: number;
  payload_kind: PayloadKind;
  payload_size: number;
  payload_preview: string;
  truncated: boolean;
  results: BindingResult[];
  suggestions: FieldSuggestion[];
}

/** Message de l'historique d'un topic (explorateur MQTT). */
export interface MessageSample {
  id: number;
  received_at: IsoDate;
  retained: boolean;
  qos: number;
  payload_kind: PayloadKind;
  payload_size: number;
  payload_preview: string;
  truncated: boolean;
}

export interface TopicSummary {
  topic: string;
  /** Révision de la dernière mise à jour. */
  rev: number;
  first_seen: IsoDate;
  received_at: IsoDate;
  message_count: number;
  retained: boolean;
  payload_kind: PayloadKind;
  payload_size: number;
  /** Début du dernier payload. */
  preview: string;
  /** Le topic alimente au moins un équipement. */
  bound: boolean;
}

export interface ExplorerTopicsResponse {
  status: MqttStatus;
  listening_until: IsoDate | null;
  publish_enabled: boolean;
  rev: number;
  /** `true` : liste complète ; sinon, topics modifiés depuis la révision demandée. */
  full: boolean;
  total_recorded: number;
  topics: TopicSummary[];
}

export interface TopicDetail {
  topic: string;
  first_seen: IsoDate;
  message_count: number;
  last: DiagnosticEntry;
  /** Du plus récent (le dernier message) au plus ancien. */
  history: MessageSample[];
}

export interface MqttPublishInput {
  topic: string;
  payload: string;
  qos: number;
  retain: boolean;
}

export interface DecodeOutcome {
  values: DecodedValue[];
  payload_timestamp: IsoDate | null;
  warnings: string[];
  ignored_reason: string | null;
}

export interface PreviewResult {
  payload_kind: PayloadKind;
  config_errors: FieldError[];
  outcome: DecodeOutcome | null;
  error: string | null;
  suggestions: FieldSuggestion[];
}

// --- Pièces et équipements --------------------------------------------------

export interface Room {
  id: Uuid;
  name: string;
  icon: string | null;
  sort_order: number;
  created_at: IsoDate;
  updated_at: IsoDate;
}

export type DeviceKind = 'sensor' | 'shutter' | 'switch' | 'garage_door' | 'gate' | 'climate' | 'energy_meter' | 'other';

export interface Device {
  id: Uuid;
  room_id: Uuid | null;
  name: string;
  kind: DeviceKind;
  enabled: boolean;
  capabilities: Record<string, unknown>;
  config: Record<string, unknown>;
  created_at: IsoDate;
  updated_at: IsoDate;
}

export interface Binding {
  id: Uuid;
  device_id: Uuid;
  topic: string;
  include_subtopics: boolean;
  enabled: boolean;
  decoder: DecoderConfig;
  stale_after_seconds: number;
  offline_after_seconds: number;
  created_at: IsoDate;
  updated_at: IsoDate;
}

export interface BindingInput {
  topic: string;
  include_subtopics: boolean;
  enabled: boolean;
  decoder: DecoderConfig;
  stale_after_seconds: number;
  offline_after_seconds: number;
}

// --- Volets -----------------------------------------------------------------

export type ShutterCommand = 'open' | 'close' | 'stop' | 'set_position';
/** `toggle` est résolu par le serveur en `on` ou `off` d'après l'état rapporté. */
export type SwitchCommand = 'on' | 'off' | 'toggle';
/** `pulse` : impulsion sur le contact sec de la motorisation ; `pedestrian` : ouverture piéton d'un portail. */
export type GateCommand = 'open' | 'close' | 'stop' | 'pulse' | 'pedestrian';
export type DeviceCommand = ShutterCommand | SwitchCommand | GateCommand;
/** Commande enregistrée : commande d'équipement ou réglages d'un climatiseur (`climate`). */
export type CommandName = DeviceCommand | 'climate';
export type PhysicalState = 'open' | 'closed' | 'opening' | 'closing' | 'stopped';

export interface ShutterCapabilities {
  open: boolean;
  close: boolean;
  stop: boolean;
  position: boolean;
}

/** `mqtt` : topics et payloads ; `shelly_http` : API HTTP d'un Shelly de 1re génération (Shelly 2.5). */
export type ShutterTransport = 'mqtt' | 'shelly_http';

export interface ShellyHttpConfig {
  /** Adresse IP ou nom du module. */
  host: string | null;
  /** Adresse MAC, vérifiée avant chaque commande et à chaque relevé. */
  mac: string | null;
  /** Numéro du volet sur le module (0 sur un Shelly 2.5). */
  channel: number;
  /** Relevé de l'état à l'arrêt (s) ; chaque seconde pendant une course. */
  poll_interval_seconds: number;
}

export interface ShutterConfig {
  transport: ShutterTransport;
  shelly: ShellyHttpConfig;
  command_topic: string | null;
  payloads: { open: string | null; close: string | null; stop: string | null; position: string | null };
  state_topic: string | null;
  state_format: 'text' | 'json';
  state_path: string | null;
  position_path: string | null;
  state_values: Record<PhysicalState, string[]>;
  invert_position: boolean;
  confirmation_timeout_seconds: number;
  min_command_interval_ms: number;
  qos: number;
  retain: boolean;
}

export interface CommandRecord {
  id: Uuid;
  device_id: Uuid;
  command: CommandName;
  value: number | null;
  status: 'pending' | 'sent' | 'confirmed' | 'timeout' | 'failed' | 'rejected' | 'unconfirmable';
  source: string;
  error: string | null;
  requested_at: IsoDate;
  sent_at: IsoDate | null;
  confirmed_at: IsoDate | null;
  /** Réglages demandés à un climatiseur. */
  details?: ClimateSettings | null;
}

export interface DeviceStateView {
  device_id: Uuid;
  state: PhysicalState | null;
  position: number | null;
  /** Prise ou interrupteur : `true` si allumé. */
  on?: boolean | null;
  reported_at: IsoDate;
}

/** Liaison avec un module piloté en HTTP. */
export interface ShellyConnection {
  /** Adresse où le module répond. */
  address: string | null;
  /** `null` tant qu'aucun relevé n'a abouti ni échoué. */
  reachable: boolean | null;
  error: string | null;
  last_seen: IsoDate | null;
}

/** Réponse de « Interroger le module » (lecture seule). */
export interface ShellyProbe {
  address: string;
  /** `SHSW-25` : Shelly 2.5. */
  model: string | null;
  generation: number;
  mac: string | null;
  auth: boolean;
  /** `roller` (volet) ou `relay`. */
  mode: string | null;
  name: string | null;
  rollers: { channel: number; state: PhysicalState | null; position: number | null; calibrated: boolean }[];
  /** Raisons qui empêchent le pilotage HTTP (vide : pilotable). */
  problems: string[];
}

export interface ShutterView {
  id: Uuid;
  name: string;
  room_id: Uuid | null;
  enabled: boolean;
  capabilities: ShutterCapabilities;
  transport: ShutterTransport;
  configured: boolean;
  has_feedback: boolean;
  missing: string[];
  /** Volet piloté en HTTP : liaison avec le module. */
  connection: ShellyConnection | null;
  state: DeviceStateView | null;
  last_command: CommandRecord | null;
  pending_command: Uuid | null;
}

/** Issue d'une commande groupée pour un volet (`record` absent : refusée avant l'envoi). */
export interface ShutterGroupResult {
  device_id: Uuid;
  name: string;
  record: CommandRecord | null;
  error: string | null;
}

// --- Prises et interrupteurs -----------------------------------------------

export interface SwitchConfig {
  command_topic: string | null;
  payload_on: string | null;
  payload_off: string | null;
  state_topic: string | null;
  state_format: 'text' | 'json';
  state_path: string | null;
  state_on: string[];
  state_off: string[];
  confirmation_timeout_seconds: number;
  min_command_interval_ms: number;
  qos: number;
  retain: boolean;
}

export interface SwitchView {
  id: Uuid;
  name: string;
  room_id: Uuid | null;
  enabled: boolean;
  configured: boolean;
  has_feedback: boolean;
  missing: string[];
  state: DeviceStateView | null;
  last_command: CommandRecord | null;
  pending_command: Uuid | null;
}

// --- Portes de garage et portails ------------------------------------------

export type GateKind = 'garage_door' | 'gate';
/** `pulse` : contact sec (bouton « pas à pas ») ; `separate` : ouvrir, fermer et arrêter distincts. */
export type GateControl = 'pulse' | 'separate';

export interface GateConfig {
  control: GateControl;
  command_topic: string | null;
  payloads: { pulse: string | null; open: string | null; close: string | null; stop: string | null; pedestrian: string | null };
  /** Topic de l'ouverture piéton (à défaut : topic de commande). */
  pedestrian_topic: string | null;
  state_topic: string | null;
  state_format: 'text' | 'json';
  state_path: string | null;
  state_values: Record<PhysicalState, string[]>;
  confirmation_timeout_seconds: number;
  min_command_interval_ms: number;
  qos: number;
  retain: boolean;
}

export interface GateView {
  id: Uuid;
  name: string;
  kind: GateKind;
  room_id: Uuid | null;
  enabled: boolean;
  control: GateControl;
  /** Arrêt disponible (commandes séparées avec payload d'arrêt). */
  can_stop: boolean;
  /** Ouverture piéton configurée. */
  pedestrian: boolean;
  configured: boolean;
  has_feedback: boolean;
  missing: string[];
  state: DeviceStateView | null;
  last_command: CommandRecord | null;
  pending_command: Uuid | null;
}

// --- Climatiseurs (modules Faikin) ------------------------------------------

export type ClimateMode = 'heat' | 'cool' | 'auto' | 'dry' | 'fan';
export type FanSpeed = 'auto' | 'quiet' | '1' | '2' | '3' | '4' | '5';

export interface ClimateConfig {
  command_topic: string | null;
  state_topic: string | null;
  report_topic: string | null;
  availability_topic: string | null;
  error_topic: string | null;
  min_temperature: number;
  max_temperature: number;
  temperature_step: number;
  confirmation_timeout_seconds: number;
  min_command_interval_ms: number;
  record_measurements: boolean;
}

/** État rapporté : chaque champ est absent tant que le module ne l'a pas transmis. */
export interface ClimateState {
  module_online?: boolean;
  online?: boolean;
  power?: boolean;
  mode?: ClimateMode;
  target_temperature?: number;
  fan?: FanSpeed;
  swing_horizontal?: boolean;
  swing_vertical?: boolean;
  econo?: boolean;
  powerful?: boolean;
  quiet?: boolean;
  comfort?: boolean;
  streamer?: boolean;
  room_temperature?: number;
  inlet_temperature?: number;
  outside_temperature?: number;
  liquid_temperature?: number;
  compressor_frequency?: number;
  fan_rpm?: number;
  heating?: boolean;
  antifreeze?: boolean;
  external_control?: boolean;
  model?: string;
}

/** Réglages envoyés : seuls les champs présents sont modifiés. */
export interface ClimateSettings {
  power?: boolean;
  mode?: ClimateMode;
  target_temperature?: number;
  fan?: FanSpeed;
  swing_horizontal?: boolean;
  swing_vertical?: boolean;
  econo?: boolean;
  powerful?: boolean;
  quiet?: boolean;
  comfort?: boolean;
  streamer?: boolean;
}

export interface ClimateView {
  id: Uuid;
  name: string;
  room_id: Uuid | null;
  enabled: boolean;
  configured: boolean;
  has_feedback: boolean;
  missing: string[];
  min_temperature: number;
  max_temperature: number;
  temperature_step: number;
  record_measurements: boolean;
  state: ClimateState | null;
  reported_at: IsoDate | null;
  /** Aucun message du module depuis plusieurs minutes. */
  stale: boolean;
  last_command: CommandRecord | null;
  pending_command: Uuid | null;
}

// --- Caméras ----------------------------------------------------------------

export type CameraState = 'unknown' | 'online' | 'unreachable' | 'disabled';

export interface CameraStatus {
  state: CameraState;
  reachable: boolean | null;
  last_check_at: IsoDate | null;
  last_reachable_at: IsoDate | null;
  gateway_ready: boolean;
  /** Codecs servis au navigateur (H.264 après transcodage). */
  tracks: string[];
  /** Codecs émis par la caméra. */
  source_tracks?: string[];
  readers: number;
  message: string | null;
  /** Fin prévue de l'enregistrement en cours. */
  recording_until?: IsoDate | null;
  /** Détection ONVIF ou par analyse de l'image (absente si désactivée). */
  activity?: CameraActivity | null;
}

export type Detection = 'motion' | 'person';
export type CameraEvent = Detection | 'offline' | 'online';

export interface CameraActivity {
  /** Abonnement aux événements de la caméra actif. */
  listening: boolean;
  listening_since: IsoDate | null;
  motion: boolean;
  person: boolean;
  last_motion_at: IsoDate | null;
  last_person_at: IsoDate | null;
  error: string | null;
}

export interface CameraView {
  id: Uuid;
  name: string;
  location: string | null;
  room_id: Uuid | null;
  enabled: boolean;
  protocol: 'auto' | 'webrtc' | 'hls';
  transcode: 'none' | 'h264_720p' | 'h264_1080p';
  always_on: boolean;
  sort_order: number;
  path_name: string;
  sub_path_name: string | null;
  onvif_enabled: boolean;
  onvif_port: number;
  /** Détection de mouvement par analyse de l'image (caméras sans ONVIF). */
  motion_detection: boolean;
  /** Sensibilité de 1 à 100. */
  motion_sensitivity: number;
  stream_url?: string;
  substream_url?: string | null;
  has_credentials?: boolean;
  status: CameraStatus;
  created_at: IsoDate;
  updated_at: IsoDate;
}

export interface CameraInput {
  name: string;
  location: string | null;
  room_id: Uuid | null;
  stream_url: string;
  substream_url: string | null;
  enabled: boolean;
  protocol: CameraView['protocol'];
  transcode: CameraView['transcode'];
  always_on: boolean;
  onvif_enabled: boolean;
  onvif_port: number;
  motion_detection: boolean;
  motion_sensitivity: number;
  username?: string | null;
  password?: string | null;
  clear_credentials?: boolean;
}

export interface ProbeResult {
  tcp_reachable: boolean;
  rtsp_status: number | null;
  codecs: string[];
  message: string;
}

export interface OnvifProbe {
  ok: boolean;
  port: number;
  detections: Detection[];
  /** Taille de la photo obtenue (octets). */
  snapshot_bytes: number | null;
  message: string;
}

export interface CameraTest {
  main: ProbeResult;
  substream: ProbeResult | null;
  onvif: OnvifProbe;
}

export interface RecordingRow {
  id: Uuid;
  camera_id: Uuid | null;
  path_name: string;
  started_at: IsoDate;
  ends_at: IsoDate;
  stopped_at: IsoDate | null;
  status: 'recording' | 'completed' | 'failed' | 'interrupted';
  reason: string;
  source: string;
  error: string | null;
  /** Taille de la copie de la vidéo (favoris), conservée sans limite de durée. */
  saved_bytes: number | null;
}

/** Détection de la chronologie (début et fin, mode de la maison, vignette). */
export interface CameraDetection {
  id: number;
  camera_id: Uuid;
  detection: Detection;
  started_at: IsoDate;
  /** `null` : en cours ou fin non reçue. */
  ended_at: IsoDate | null;
  house_mode: HouseMode | null;
  has_snapshot: boolean;
  /** Conservée au-delà de la durée de conservation des enregistrements. */
  favorite: boolean;
}

export interface CameraTimeline {
  /** Journée locale (AAAA-MM-JJ). */
  date: string;
  from: IsoDate;
  to: IsoDate;
  detections: CameraDetection[];
  recordings: RecordingRow[];
}

/** Favoris tous jours confondus (les plus récents d'abord) et vidéos qui les couvrent. */
export interface CameraFavorites {
  detections: CameraDetection[];
  recordings: RecordingRow[];
}

/** Suppression groupée : détections supprimées et vidéos effacées avec elles. */
export interface DeletedDetections {
  deleted: number;
  videos: number;
}

export interface GatewayStatus {
  enabled: boolean;
  reachable: boolean;
  version: string | null;
  last_check_at: IsoDate | null;
  last_error: string | null;
  last_sync_at: IsoDate | null;
  managed_paths: number;
}

// --- Événements et alertes --------------------------------------------------

export type Severity = 'debug' | 'info' | 'warning' | 'error' | 'critical';
export type EventCategory =
  | 'mqtt'
  | 'sensor'
  | 'camera'
  | 'device'
  | 'automation'
  | 'alert'
  | 'storage'
  | 'system'
  | 'security'
  | 'weather'
  | 'config';

export interface EventRecord {
  id?: number;
  ts: IsoDate;
  category: EventCategory;
  severity: Severity;
  source: string;
  device_id: Uuid | null;
  camera_id: Uuid | null;
  message: string;
  details: unknown;
}

export type AlertKind =
  | 'sensor_stale'
  | 'temperature_low'
  | 'temperature_high'
  | 'measurement_low'
  | 'measurement_high'
  | 'smoke_alarm'
  /** Seuil : chute de température en °C sur 15 minutes au plus. */
  | 'window_open'
  | 'camera_down'
  | 'mqtt_down'
  | 'storage_error'
  | 'service_anomaly';

export interface AlertRecord {
  id: Uuid;
  rule_id: Uuid | null;
  dedup_key: string;
  kind: AlertKind;
  severity: Exclude<Severity, 'debug'>;
  source: string;
  device_id: Uuid | null;
  camera_id: Uuid | null;
  message: string;
  value: number | null;
  started_at: IsoDate;
  last_seen_at: IsoDate;
  resolved_at: IsoDate | null;
  acknowledged_at: IsoDate | null;
  acknowledged_by: string | null;
  notification_count: number;
  last_notified_at: IsoDate | null;
}

export interface AlertRule {
  id: Uuid;
  name: string;
  kind: AlertKind;
  enabled: boolean;
  device_id: Uuid | null;
  camera_id: Uuid | null;
  threshold: number | null;
  /** Type de mesure surveillé (measurement_low / measurement_high). */
  measurement_kind: string | null;
  /** Marge de retour à la normale. */
  hysteresis: number | null;
  delay_seconds: number;
  severity: Exclude<Severity, 'debug'>;
  renotify_after_seconds: number;
  created_at: IsoDate;
  updated_at: IsoDate;
}

export type AlertRuleInput = Omit<AlertRule, 'id' | 'created_at' | 'updated_at'>;

export interface NotificationMessage {
  kind?: 'alert' | 'reminder' | 'resolved' | 'automation';
  title: string;
  message: string;
  severity: Severity;
  alert_id: Uuid | null;
  ts: IsoDate;
}

// --- Mode de la maison ------------------------------------------------------

export type HouseMode = 'home' | 'away' | 'vacation';

export interface HouseState {
  mode: HouseMode;
  since: IsoDate;
  /** Auteur du changement : `user:…`, `automation:…` ou `system`. */
  changed_by: string;
}

// --- Babyphone --------------------------------------------------------------

/** Quand les alertes sont envoyées : en permanence, sur une plage horaire ou après armement. */
export type BabyphoneMonitoring = 'always' | 'schedule' | 'manual';

export interface BabyphoneSettings {
  /** Module affiché ; masqué : absent du menu, des blocs et du kiosque, écoute arrêtée. */
  enabled: boolean;
  name: string;
  camera_id: Uuid | null;
  /** Préfixe MQTT de la caméra si c'est une Shelly : vision de nuit et mouvement réglés en RPC. */
  camera_mqtt_prefix: string | null;
  use_substream: boolean;
  sensor_device_id: Uuid | null;
  temperature_min: number;
  temperature_max: number;
  humidity_min: number;
  humidity_max: number;
  sound_detection: boolean;
  sound_stream: 'main' | 'sub';
  /** Seuil du bruit en dBFS (-90 à -5). */
  sound_threshold_db: number;
  sound_trigger_seconds: number;
  sound_calm_seconds: number;
  motion_alerts: boolean;
  temperature_alerts: boolean;
  monitoring: BabyphoneMonitoring;
  schedule_start: string;
  schedule_end: string;
  notifications: boolean;
  notification_severity: Exclude<Severity, 'debug'>;
  notification_photo: boolean;
  notification_interval_minutes: number;
  record_on_sound: boolean;
  record_seconds: number;
}

export interface BabyphoneSound {
  listening: boolean;
  /** Niveau le plus fort de la dernière seconde (dBFS). */
  level_db: number | null;
  /** Épisode de bruit (pleurs) en cours. */
  noise: boolean;
  noise_since: IsoDate | null;
  last_noise_at: IsoDate | null;
  error: string | null;
}

export type BabyphoneZone = 'ok' | 'low' | 'high';

export interface BabyphoneStatus {
  enabled: boolean;
  arm: { armed: boolean; since: IsoDate; changed_by: string };
  /** Surveillance en cours : les alertes sont envoyées. */
  monitoring_active: boolean;
  sound: BabyphoneSound;
  temperature_zone: BabyphoneZone;
  humidity_zone: BabyphoneZone;
}

export interface BabyphoneView extends BabyphoneStatus {
  /** Événements des dernières 24 h, du plus récent au plus ancien. */
  journal: EventRecord[];
}

/** Vision de nuit d'une caméra Shelly : bascule automatique, jour ou nuit forcés. */
export type NightVisionMode = 'auto' | 'day' | 'night';
export type MotionSensitivity = 'low' | 'medium' | 'high';

/** Réglages d'une caméra Shelly ; `null` : non annoncé par la caméra (lecture) ou inchangé (écriture). */
export interface CameraTuning {
  night_vision_mode: NightVisionMode | null;
  /** LED infrarouges allumées en mode nuit (pas de réglage d'intensité). */
  ir_leds: boolean | null;
  /** Luminosité ambiante de la bascule jour/nuit (0–100, mode automatique). */
  light_threshold: number | null;
  /** Sensibilité de la bascule jour/nuit : 0 la plus stable, 100 la plus réactive. */
  day_night_sensitivity: number | null;
  motion_sensitivity: MotionSensitivity | null;
}

export interface CameraTuningView {
  prefix: string;
  settings: CameraTuning;
  /** Réglages absents ou non reconnus dans la réponse de la caméra. */
  unsupported: string[];
  restart_required: boolean;
}

// --- Automatisations --------------------------------------------------------

export type CompareOp = '<' | '<=' | '>' | '>=';

export type SunEvent = 'sunrise' | 'sunset';

export type Trigger =
  | { type: 'measurement'; device_id: Uuid; kind: string; op: CompareOp; value: number }
  | { type: 'schedule'; at: string; days: number[] }
  | { type: 'interval'; minutes: number }
  /** Lever ou coucher du soleil à la position de la maison ; `offset_minutes` de −180 (avant) à 180 (après). */
  | { type: 'sun'; event: SunEvent; offset_minutes: number; days: number[] }
  | { type: 'alert'; kind?: AlertKind | null }
  /** `camera_id` absent : toutes les caméras. */
  | { type: 'camera'; camera_id?: Uuid | null; event: CameraEvent }
  /** `mode` absent : tout changement de mode. */
  | { type: 'house_mode'; mode?: HouseMode | null }
  /** Arrivée d'un téléphone suivi dans la zone ou départ ; `tracker_id` absent : n'importe quel téléphone. */
  | { type: 'zone'; tracker_id?: Uuid | null; event: ZoneEvent; center?: GeoPoint | null; radius_meters: number };

export type ZoneEvent = 'enter' | 'leave';

/** Centre d'une zone ; absent : position de la maison (Configuration › Météo). */
export interface GeoPoint {
  latitude: number;
  longitude: number;
}

export type Condition =
  | { type: 'measurement'; device_id: Uuid; kind: string; op: CompareOp; value: number }
  | { type: 'time_between'; start: string; end: string }
  /** Il fait jour (entre le lever et le coucher du soleil) ou nuit. */
  | { type: 'daylight'; daylight: boolean }
  | { type: 'weather'; field: string; op: CompareOp; value: number }
  | { type: 'sensor_fresh'; device_id: Uuid }
  /** Activité dans les `within_minutes` dernières minutes (`detected`) ou absence d'activité. */
  | { type: 'camera_activity'; camera_id: Uuid; detection: Detection; within_minutes: number; detected: boolean }
  | { type: 'house_mode'; modes: HouseMode[] }
  /** Téléphone dans la zone (`inside`) ou dehors ; `tracker_id` absent : au moins un téléphone (ou aucun). */
  | { type: 'zone'; tracker_id?: Uuid | null; center?: GeoPoint | null; radius_meters: number; inside: boolean };

/** Photo jointe : caméra du déclencheur ou caméra désignée. */
export type PhotoSource = { from: 'trigger' } | { from: 'camera'; camera_id: Uuid };

export type Action =
  | { type: 'notify'; severity: Severity; message: string; photo?: PhotoSource | null }
  | { type: 'log_event'; message: string }
  | { type: 'device_command'; device_id: Uuid; command: DeviceCommand; value?: number | null }
  | { type: 'climate_control'; device_id: Uuid; settings: ClimateSettings }
  | { type: 'delay'; seconds: number }
  | { type: 'record_camera'; camera_id: Uuid; seconds?: number | null }
  | { type: 'set_house_mode'; mode: HouseMode }
  /** Branche « Si / Sinon » : conditions évaluées quand l'action est atteinte, puis la suite reprend. */
  | { type: 'if'; conditions: Condition[]; then: Action[]; else: Action[] };

export interface AutomationDefinition {
  trigger: Trigger;
  conditions: Condition[];
  actions: Action[];
}

export interface AutomationRule {
  id: Uuid;
  name: string;
  description: string | null;
  enabled: boolean;
  definition: AutomationDefinition;
  min_interval_seconds: number;
  last_run_at: IsoDate | null;
  created_at: IsoDate;
  updated_at: IsoDate;
}

export interface AutomationInput {
  name: string;
  description: string | null;
  enabled: boolean;
  definition: AutomationDefinition;
  min_interval_seconds: number;
}

export interface AutomationRun {
  id: number;
  rule_id: Uuid;
  started_at: IsoDate;
  finished_at: IsoDate | null;
  status: 'success' | 'partial' | 'skipped' | 'failed' | 'blocked';
  trigger_info: unknown;
  result: unknown;
  error: string | null;
}

// --- Météo ------------------------------------------------------------------

export interface CurrentWeather {
  time: string | null;
  temperature: number | null;
  apparent_temperature: number | null;
  humidity: number | null;
  precipitation: number | null;
  weather_code: number | null;
  wind_speed: number | null;
  wind_gusts: number | null;
  wind_direction: number | null;
  is_day: boolean | null;
}

export interface HourlyPoint {
  time: string;
  temperature: number | null;
  precipitation_probability: number | null;
  precipitation: number | null;
  weather_code: number | null;
  wind_speed: number | null;
  /** Irradiance sur le plan des panneaux (W/m²). */
  irradiance?: number | null;
}

export interface DailyPoint {
  date: string;
  weather_code: number | null;
  temperature_max: number | null;
  temperature_min: number | null;
  precipitation_sum: number | null;
  precipitation_probability_max: number | null;
  wind_speed_max: number | null;
  wind_gusts_max: number | null;
  sunrise: string | null;
  sunset: string | null;
  /** Énergie solaire reçue sur le plan des panneaux (Wh/m²). */
  solar_irradiation?: number | null;
}

export interface WeatherSnapshot {
  provider: string;
  attribution: string;
  location: { name: string | null; latitude: number; longitude: number };
  fetched_at: IsoDate;
  data: { timezone: string | null; current: CurrentWeather; hourly: HourlyPoint[]; daily: DailyPoint[]; pollen?: PollenData | null };
}

export interface WeatherResponse {
  enabled: boolean;
  configured: boolean;
  location_name: string | null;
  refresh_minutes: number;
  snapshot: WeatherSnapshot | null;
  status: { last_attempt_at: IsoDate | null; last_error: string | null; last_error_at: IsoDate | null; pollen_error?: string | null };
  stale: boolean;
}

export interface GeoResult {
  name: string;
  admin1: string | null;
  country: string | null;
  latitude: number;
  longitude: number;
}

// --- Pollens et allergies ---------------------------------------------------

export type PollenTaxon = 'alder' | 'birch' | 'grass' | 'mugwort' | 'olive' | 'ragweed';

/** Concentration par taxon (grains/m³). */
export type PollenLevels = Record<PollenTaxon, number | null>;

export interface PollenDay {
  /** Date locale AAAA-MM-JJ. */
  date: string;
  /** Pic de la journée. */
  levels: PollenLevels;
}

export interface PollenData {
  attribution: string;
  current: PollenLevels;
  daily: PollenDay[];
}

export type Symptom =
  | 'sneezing'
  | 'runny_nose'
  | 'blocked_nose'
  | 'itchy_eyes'
  | 'itchy_throat'
  | 'cough'
  | 'breathing'
  | 'skin'
  | 'fatigue'
  | 'headache';

export interface AllergyEntryInput {
  /** 0 (aucune gêne) à 4 (très forte). */
  severity: number;
  symptoms: Symptom[];
  medication: boolean;
  note: string | null;
}

export interface AllergyEntry extends AllergyEntryInput {
  day: string;
  updated_at: IsoDate;
}

export interface AllergyJournal {
  from: string;
  to: string;
  entries: AllergyEntry[];
  pollen: PollenDay[];
}

// --- Énergie ----------------------------------------------------------------

export interface MetricRef {
  device_id: Uuid;
  kind: string;
  /** Topic MQTT de la liaison à utiliser quand l'équipement en expose plusieurs pour ce type de mesure. */
  topic?: string | null;
}

/** Source de mesure reçue : un équipement, un type et, pour une liaison MQTT, son topic. */
export interface MeasurementSource {
  device_id: Uuid;
  device_name: string;
  kind: string;
  unit: string;
  topic: string | null;
}

export type EnergyRole =
  | 'pv_power'
  | 'consumption_power'
  | 'grid_import_power'
  | 'grid_export_power'
  | 'pv_energy_total'
  | 'consumption_energy_total'
  | 'grid_import_energy_total'
  | 'grid_export_energy_total';

export type EnergyRoles = Record<EnergyRole, MetricRef | null>;

export interface RoleValue {
  role: EnergyRole;
  device_id: Uuid;
  kind: string;
  topic?: string | null;
  value: number | null;
  unit: string | null;
  ts: IsoDate | null;
  freshness: Freshness;
}

export type TariffMode = 'none' | 'base' | 'peak_offpeak';

export interface TariffSettings {
  mode: TariffMode;
  base_price: number | null;
  peak_price: number | null;
  offpeak_price: number | null;
  offpeak_hours: { start: string; end: string }[];
  export_price: number | null;
}

export interface PvSystem {
  peak_power_kw: number | null;
  tilt: number;
  azimuth: number;
  performance_ratio: number;
}

export interface EnergySettings {
  roles: EnergyRoles;
  tariff: TariffSettings;
  pv_system: PvSystem;
}

export interface CostBreakdown {
  energy_wh: number;
  peak_wh: number;
  offpeak_wh: number;
  cost: number;
}

export interface PvForecast {
  peak_power_kw: number;
  days: { date: string; energy_wh: number }[];
  hourly: { time: string; power_w: number }[];
}

export interface EnergySummary {
  configured: boolean;
  roles: EnergyRoles;
  current: RoleValue[];
  today: { pv_wh: number | null; consumption_wh: number | null; grid_import_wh: number | null; grid_export_wh: number | null };
  self_consumption: { rate: number | null; self_consumed_wh: number | null; reason: string | null };
  tariff_mode?: TariffMode;
  cost?: {
    mode: TariffMode;
    basis: 'grid_import' | 'consumption';
    today: CostBreakdown;
    month: CostBreakdown;
    export_today: number | null;
    export_month: number | null;
  } | null;
  cost_reason?: string | null;
  pv_forecast?: PvForecast | null;
}

export interface EnergyHistory {
  role: EnergyRole;
  period: 'day' | 'month' | 'year';
  unit: 'Wh';
  series: { period: string; energy_wh: number | null; samples: number }[];
}

// --- Paramètres -------------------------------------------------------------

export interface GeneralSettings {
  theme: 'system' | 'light' | 'dark';
  temperature_unit: 'celsius' | 'fahrenheit';
  timezone: string;
  dashboard_camera_previews: number;
  show_humidity: boolean;
  outdoor_device_id: Uuid | null;
}

export interface WeatherSettings {
  enabled: boolean;
  provider: string;
  latitude: number | null;
  longitude: number | null;
  location_name: string | null;
  refresh_minutes: number;
}

export interface RetentionSettings {
  raw_measurements_days: number;
  hourly_measurements_days: number;
  events_days: number;
  alerts_days: number;
  commands_days: number;
  automation_runs_days: number;
  location_points_days: number;
}

export interface CameraDisplaySettings {
  layout: 'auto' | '1' | '2' | '3' | '4';
  max_simultaneous_streams: number;
  recording_enabled: boolean;
  recording_retention_days: number;
  recording_default_seconds: number;
  /** Secondes conservées avant chaque événement (0 : désactivé, 60 au plus). */
  pre_record_seconds: number;
  detection_snapshots: boolean;
}

/** Broker du tableau de bord : existant, intégré, ou intégré et relié à l'existant. */
export type MqttMode = 'external' | 'internal' | 'mixed';

export interface MqttSettings {
  mode: MqttMode;
  enabled: boolean;
  /** Broker existant (modes externe et mixte). */
  host: string;
  port: number;
  username: string | null;
  client_id: string;
  keep_alive_seconds: number;
  reconnect_min_seconds: number;
  reconnect_max_seconds: number;
  discovery_filters: string[];
  auto_discovery: boolean;
  ha_discovery_prefix: string;
  log_measurement_events: boolean;
}

export type DiscoverySource = 'home_assistant' | 'shelly' | 'json' | 'topics';

/** Liaison MQTT proposée pour un capteur découvert. */
export interface ProposedBinding {
  topic: string;
  include_subtopics: boolean;
  decoder: DecoderConfig;
  kinds: string[];
  /** Délais adaptés à un appareil sur batterie qui ne se réveille que périodiquement (null : par défaut). */
  stale_after_seconds: number | null;
  offline_after_seconds: number | null;
}

/** Volet découvert (Shelly Gen2/Gen3), proposé avec sa configuration de commande. */
export interface ProposedShutter {
  capabilities: ShutterCapabilities;
  config: ShutterConfig;
  /** Dernier état rapporté par le module (`stopped`, `closing`, `calibrating`…). */
  state: string | null;
  position: number | null;
}

export interface DiscoveredDevice {
  key: string;
  source: DiscoverySource;
  name: string;
  model: string | null;
  manufacturer: string | null;
  bindings: ProposedBinding[];
  /** Volet : créé sans liaison de mesure. */
  shutter: ProposedShutter | null;
  samples: { kind: string; value: number; unit: string }[];
  issues: string[];
  first_seen: IsoDate;
  last_seen: IsoDate;
  configured: boolean;
  ignored: boolean;
}

export interface DiscoveryResponse {
  auto_discovery: boolean;
  /** Fin du scan en cours (souscription temporaire à « # »). */
  scan_ends_at: IsoDate | null;
  devices: DiscoveredDevice[];
}

export interface ScannedHost {
  ip: string;
  /** Nom obtenu par résolution DNS inverse. */
  hostname: string | null;
  latency_ms: number;
  open_ports: { port: number; service: string }[];
  /** Titre de la page web de l'appareil. */
  http_title: string | null;
  /** Logiciel du serveur web (en-tête « Server »). */
  http_server: string | null;
  /** Type d'appareil probable d'après les ports ouverts et la page web. */
  hint: string | null;
  /** Nom donné à l'appareil dans sa propre configuration (module Shelly). */
  device_name: string | null;
  /** Modèle annoncé par l'appareil. */
  model: string | null;
  /** Adresse MAC annoncée par l'appareil. */
  mac: string | null;
  /** Identifiant de l'appareil (module Shelly). */
  device_id: string | null;
  /** Préfixe de ses topics, MQTT activé sur l'appareil. */
  mqtt_prefix: string | null;
  /** Appareil déjà configuré (broker MQTT, caméra, équipement utilisant ses topics MQTT). */
  known: string | null;
}

export interface NetworkScan {
  target: string;
  state: 'running' | 'done' | 'cancelled';
  started_at: IsoDate;
  finished_at: IsoDate | null;
  total: number;
  scanned: number;
  /** Ping utilisable (sinon, détection par ports TCP uniquement). */
  ping: boolean;
  hosts: ScannedHost[];
}

export interface NetworkScanResponse {
  scan: NetworkScan | null;
  suggestions: string[];
  allowed_networks: string[];
  max_hosts: number;
  ports: { port: number; service: string }[];
}

export interface SecuritySettings {
  anonymous_read: boolean;
  device_commands_enabled: boolean;
}

export type PushProvider = 'ntfy' | 'gotify' | 'telegram';

export interface PushSettings {
  enabled: boolean;
  provider: PushProvider;
  server_url: string | null;
  topic: string | null;
  chat_id: string | null;
  min_severity: Severity;
  send_resolved: boolean;
}

export interface PushStatus {
  sent: number;
  failed: number;
  last_success_at: IsoDate | null;
  last_error: string | null;
  last_error_at: IsoDate | null;
}

export interface WebPushSettings {
  enabled: boolean;
  min_severity: Severity;
  send_resolved: boolean;
}

export interface NotificationSettings {
  ui_enabled: boolean;
  ui_min_severity: Severity;
  email_enabled: boolean;
  push: PushSettings;
  web_push: WebPushSettings;
}

/** Abonnement Web Push d'un appareil (navigateur ou application installée). */
export interface WebPushSubscription {
  id: Uuid;
  endpoint: string;
  user_agent: string | null;
  created_at: IsoDate;
  last_success_at: IsoDate | null;
  last_error: string | null;
  last_error_at: IsoDate | null;
}

export interface WebPushInfo {
  /** Clé publique VAPID (base64url), `applicationServerKey` des abonnements. */
  public_key: string;
  enabled: boolean;
  subscriptions: WebPushSubscription[];
}

/** Appareil d'affichage (navigateur, tablette murale, application installée), sans sa personnalisation. */
export interface DisplayDeviceSummary {
  id: Uuid;
  name: string;
  user_agent: string | null;
  created_at: IsoDate;
  /** Dernier enregistrement de la personnalisation (sa révision). */
  updated_at: IsoDate;
  last_seen_at: IsoDate;
}

export interface DisplayDevice extends DisplayDeviceSummary {
  /** Valeurs du stockage du navigateur, par clé (`shd-…`). */
  prefs: Record<string, string>;
}

export interface DisplayDeviceInput {
  name: string;
  prefs: Record<string, string>;
}

export interface AutomationSettings {
  emergency_stop: boolean;
  max_runs_per_minute: number;
}

export interface Settings {
  general: GeneralSettings;
  weather: WeatherSettings;
  retention: RetentionSettings;
  cameras: CameraDisplaySettings;
  mqtt: MqttSettings;
  security: SecuritySettings;
  notifications: NotificationSettings;
  automation: AutomationSettings;
  energy: EnergySettings;
  comfort: ComfortSettings;
  matter: MatterSettings;
  babyphone: BabyphoneSettings;
}

export interface SettingsResponse extends Partial<Settings> {
  meta: {
    mqtt_password_source?: PasswordSource;
    /**
     * Broker intégré : disponible en déploiement Docker uniquement.
     * `public_host` : IP LAN de la machine Docker (MQTT_BROKER_PUBLIC_HOST ou
     * WEBRTC_PUBLIC_HOST), `null` si elle n'est pas configurée.
     */
    mqtt_broker?: { available: boolean; public_port: number; public_host?: string | null; dashboard_username: string };
    allowed_networks?: string[];
    cookie_secure?: boolean;
    gateway_enabled?: boolean;
    push_token_set?: boolean;
    push_status?: PushStatus;
    web_push_status?: PushStatus;
  };
}

export interface UserRow {
  id: Uuid;
  username: string;
  role: Role;
  enabled: boolean;
  totp_enabled: boolean;
  created_at: IsoDate;
  last_login_at: IsoDate | null;
}

// --- Plans de la maison -----------------------------------------------------

/** Emplacement sur le plan, en fraction de la largeur (`x`) et de la hauteur (`y`) de l'image. */
export interface PlanItem {
  kind: 'device' | 'camera';
  id: Uuid;
  x: number;
  y: number;
}

export interface FloorPlan {
  id: Uuid;
  name: string;
  sort_order: number;
  items: PlanItem[];
  /** `null` : aucune image envoyée. */
  image_type: string | null;
  created_at: IsoDate;
  updated_at: IsoDate;
}

// --- Vue d'ensemble et santé ------------------------------------------------

export interface Overview {
  server_time: IsoDate;
  house: HouseState;
  sensors: SensorView[];
  mqtt: MqttStatus;
  cameras: CameraView[];
  weather: WeatherResponse;
  energy_configured: boolean;
  active_alerts: AlertRecord[];
  active_alert_count: number;
  recent_events: EventRecord[];
  gateway: GatewayStatus;
}

export interface PersistStats {
  enqueued: number;
  persisted: number;
  dropped: number;
  failed_batches: number;
  consecutive_failures: number;
  pending: number;
  last_error: string | null;
  last_error_at: IsoDate | null;
  last_success_at: IsoDate | null;
  healthy: boolean;
}

export interface SystemHealth {
  version: string;
  server_time: IsoDate;
  started_at: IsoDate;
  uptime_seconds: number;
  database: { status: 'ok' | 'error'; latency_ms?: number; pool_size?: number; idle?: number; error?: string };
  mqtt: MqttStatus;
  persistence: PersistStats;
  events_dropped: number;
  gateway: GatewayStatus;
  cameras: { id: Uuid; name: string; enabled: boolean; path: string; status: CameraStatus }[];
  sensors: {
    device_id: Uuid;
    name: string;
    room_name: string | null;
    health: SensorHealth;
    last_update: IsoDate | null;
    age_seconds: number | null;
    bindings: { topic: string; last_message_at: IsoDate | null; message_count: number; error_count: number; last_error: string | null }[];
  }[];
  weather: { enabled: boolean; configured: boolean; fetched_at: IsoDate | null; status: WeatherResponse['status'] };
  recent_errors: EventRecord[];
  websocket_clients: number;
  subscriptions: string[];
}

/** Équipements présentés aux assistants vocaux par le pont Matter. */
export interface MatterSettings {
  /** Interrupteurs « Mode présent », « Mode absent », « Mode vacances ». */
  expose_house_modes: boolean;
  devices: Uuid[];
}

export interface MatterBridgeReport {
  version: string;
  commissioned: boolean;
  /** Présents tant que le pont accepte un nouvel appairage. */
  pairing: { qr: string; manual: string } | null;
  fabrics: { vendor_id: number; label: string }[];
  endpoints: number;
}

export interface MatterStatus {
  /** Jeton du pont défini côté serveur (MATTER_BRIDGE_TOKEN). */
  configured: boolean;
  online: boolean;
  last_seen: string | null;
  report: MatterBridgeReport | null;
  ecosystems: string[];
  qr_svg: string | null;
}

/** Fichier de configuration exporté (format `smart-home-dashboard/config`). */
export interface ConfigFile {
  format: string;
  version: number;
  exported_at?: string;
  app_version?: string;
  secrets?: unknown;
  [section: string]: unknown;
}

export type ConfigSection = 'settings' | 'rooms' | 'devices' | 'cameras' | 'alert_rules' | 'automations' | 'floor_plans' | 'discovery_ignored';

/** replace : les éléments absents du fichier sont supprimés ; merge : ajout et mise à jour seulement. */
export type ImportMode = 'replace' | 'merge';

export interface ConfigImportRequest {
  file: ConfigFile;
  mode: ImportMode;
  sections?: ConfigSection[];
  passphrase?: string;
  dry_run: boolean;
}

export interface ConfigSectionReport {
  created: number;
  updated: number;
  deleted: number;
  deleted_names: string[];
}

export interface ConfigImportReport {
  dry_run: boolean;
  mode: ImportMode;
  exported_at: string | null;
  app_version: string | null;
  /** Sections présentes dans le fichier. */
  available: ConfigSection[];
  sections: Partial<Record<ConfigSection, ConfigSectionReport>>;
  settings_sections: string[];
  /** none : aucun secret ; locked : phrase de passe non fournie ; unlocked : déchiffrés. */
  secrets: 'none' | 'locked' | 'unlocked';
  warnings: string[];
}

// ---------------------------------------------------------------------------
// Suivi de position des téléphones
// ---------------------------------------------------------------------------

/** Relevé GPS d'un téléphone. */
export interface LocationPoint {
  /** Instant du relevé (horloge du téléphone). */
  recorded_at: IsoDate;
  latitude: number;
  longitude: number;
  /** Mètres au-dessus de l'ellipsoïde WGS 84. */
  altitude: number | null;
  /** Mètres par seconde. */
  speed: number | null;
  /** Cap en degrés (0 = nord). */
  bearing: number | null;
  /** Rayon d'incertitude horizontale, en mètres. */
  accuracy: number | null;
  /** Charge de la batterie, en pourcentage. */
  battery: number | null;
}

export interface LocationTracker {
  id: Uuid;
  name: string;
  enabled: boolean;
  created_at: IsoDate;
  /** Dernier envoi accepté, même sans nouveau relevé. */
  last_seen_at: IsoDate | null;
  app_version: string | null;
  last_point: LocationPoint | null;
}

/** Configuration à transmettre au téléphone : le jeton n'est affiché qu'une fois. */
export interface LocationSetup {
  token: string;
  server_url: string;
  /** Lien `shd-localisation://setup?…` ouvert par l'application. */
  link: string;
  /** QR code du lien (SVG). */
  qr_svg: string;
}

export interface LocationTrackerCreated {
  tracker: LocationTracker;
  setup: LocationSetup;
}

export interface LocationTrack {
  tracker_id: Uuid;
  from: IsoDate;
  to: IsoDate;
  /** Du plus ancien au plus récent. */
  points: LocationPoint[];
  /** Période trop chargée : seuls les relevés les plus récents sont présents. */
  truncated: boolean;
}
