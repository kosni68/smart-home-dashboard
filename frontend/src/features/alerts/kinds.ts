import type { AlertKind } from '@/types/api';

export const alertKindLabels: Record<AlertKind, string> = {
  sensor_stale: 'Capteur sans données récentes',
  temperature_low: 'Température trop basse',
  temperature_high: 'Température trop élevée',
  measurement_low: 'Mesure sous un seuil (batterie, humidité…)',
  measurement_high: 'Mesure au-dessus d’un seuil (humidité, CO₂…)',
  smoke_alarm: 'Fumée détectée (détecteur de fumée)',
  window_open: 'Fenêtre ouverte probable (chute rapide de température)',
  camera_down: 'Caméra indisponible',
  mqtt_down: 'Perte de connexion MQTT',
  storage_error: 'Erreur persistante de stockage',
  service_anomaly: 'Anomalie de service',
};

export const alertKindOrder = Object.keys(alertKindLabels) as AlertKind[];
