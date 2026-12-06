//! Pipeline de traitement des messages MQTT :
//! 1. décodage et validation selon chaque liaison correspondante ;
//! 2. mise à jour de l'état courant du capteur ;
//! 3. mise en file de persistance (non bloquante) ;
//! 4. événements internes et notification WebSocket ;
//! 5. enregistrement dans la mémoire de diagnostic.

use serde::Serialize;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::{
    Reading,
    decoder::{self, resolve_timestamp},
};
use crate::{
    automation::MeasurementSignal,
    events::{Category, NewEvent, Severity},
    mqtt::{
        InboundMessage,
        diagnostics::{BindingResult, BindingResultStatus, RawMessage},
        rpc,
    },
    state::AppState,
    storage::persister::MeasurementRow,
};

#[derive(Debug, Clone, Serialize)]
pub struct MeasurementMessage<'a> {
    pub device_id: Uuid,
    pub device_name: &'a str,
    pub persisted: bool,
    #[serde(flatten)]
    pub reading: &'a Reading,
}

pub async fn run_processor(state: AppState, mut rx: mpsc::Receiver<InboundMessage>, shutdown: CancellationToken) {
    loop {
        let msg = tokio::select! {
            maybe = rx.recv() => match maybe {
                Some(msg) => msg,
                None => break,
            },
            _ = shutdown.cancelled() => break,
        };
        process_message(&state, msg).await;
    }
}

pub async fn process_message(state: &AppState, msg: InboundMessage) {
    // Réponse à une requête RPC (réglages d'une caméra Shelly) : remise à
    // l'appel en attente ; le message reste visible dans l'explorateur.
    if msg.topic == rpc::response_topic() {
        state.rpc.handle_response(&msg.payload);
    }
    let mut results = Vec::new();
    let log_measurements = state.settings.get().mqtt.log_measurement_events;

    for (binding, device_name) in state.sensors.matching_bindings(&msg.topic) {
        state.sensors.record_message(binding.id, &msg.topic, msg.received_at);
        let decoder = match &binding.decoder {
            Ok(d) => d,
            Err(e) => {
                state.sensors.record_error(binding.id, msg.received_at, e);
                results.push(result(
                    &binding.id,
                    binding.device_id,
                    &device_name,
                    BindingResultStatus::Error,
                    vec![],
                    Some(e.clone()),
                    None,
                ));
                continue;
            }
        };
        match decoder::decode(decoder, &msg.topic, &msg.payload) {
            Ok(outcome) if outcome.values.is_empty() => {
                let reason = outcome.ignored_reason.unwrap_or_else(|| "aucune valeur".into());
                state.sensors.record_ignored(binding.id, &reason);
                results.push(result(
                    &binding.id,
                    binding.device_id,
                    &device_name,
                    BindingResultStatus::Ignored,
                    vec![],
                    Some(reason),
                    None,
                ));
            }
            Ok(outcome) => {
                let resolved = resolve_timestamp(outcome.payload_timestamp, msg.received_at, msg.retained);
                for value in &outcome.values {
                    let reading = Reading {
                        kind: value.kind.clone(),
                        value: value.value,
                        unit: value.unit.clone(),
                        ts: resolved.ts,
                        ts_source: resolved.source,
                        received_at: msg.received_at,
                        binding_id: Some(binding.id),
                        topic: Some(msg.topic.clone()),
                    };
                    let update = state
                        .sensors
                        .record_valid(binding.id, binding.device_id, reading.clone());
                    if update.duplicate {
                        continue;
                    }
                    let persisted = resolved.source.persistable()
                        && state.persister.enqueue(MeasurementRow {
                            device_id: binding.device_id,
                            kind: reading.kind.clone(),
                            ts: reading.ts,
                            value: reading.value,
                            unit: reading.unit.clone(),
                            binding_id: Some(binding.id),
                            received_at: reading.received_at,
                        });
                    if update.stored {
                        // Alarme de fumée : alertes évaluées sans attendre le cycle suivant.
                        if reading.kind == "smoke" {
                            state.alert_check.notify_one();
                        }
                        state.hub.publish(
                            "measurement",
                            &MeasurementMessage {
                                device_id: binding.device_id,
                                device_name: &device_name,
                                persisted,
                                reading: &reading,
                            },
                        );
                        state.automation.notify_measurement(MeasurementSignal {
                            device_id: binding.device_id,
                            kind: reading.kind.clone(),
                            value: reading.value,
                        });
                    }
                    if log_measurements {
                        state.events.emit(
                            NewEvent::new(
                                Category::Sensor,
                                Severity::Debug,
                                "mqtt",
                                format!("{device_name} : {} = {} {}", reading.kind, reading.value, reading.unit),
                            )
                            .device(binding.device_id),
                        );
                    }
                }
                let mut notes = outcome.warnings.clone();
                notes.extend(resolved.warning.clone());
                results.push(result(
                    &binding.id,
                    binding.device_id,
                    &device_name,
                    BindingResultStatus::Ok,
                    outcome.values,
                    (!notes.is_empty()).then(|| notes.join(" ; ")),
                    Some(resolved.source),
                ));
            }
            Err(err) => {
                if state.sensors.record_error(binding.id, msg.received_at, &err.0) {
                    state.events.emit(
                        NewEvent::new(
                            Category::Sensor,
                            Severity::Warning,
                            "mqtt",
                            format!("Message invalide pour {device_name} sur « {} » : {}", msg.topic, err.0),
                        )
                        .device(binding.device_id),
                    );
                }
                results.push(result(
                    &binding.id,
                    binding.device_id,
                    &device_name,
                    BindingResultStatus::Error,
                    vec![],
                    Some(err.0),
                    None,
                ));
            }
        }
    }

    results.extend(state.devices.handle_state_message(state, &msg).await);
    results.extend(state.climate.handle_message(state, &msg).await);

    state.diagnostics.record(
        RawMessage {
            topic: &msg.topic,
            payload: &msg.payload,
            retained: msg.retained,
            qos: msg.qos,
            received_at: msg.received_at,
        },
        results,
    );

    let mqtt = state.settings.get().mqtt;
    // Statistiques du broker ($SYS, souscrites par l'explorateur) : jamais des capteurs.
    if !msg.topic.starts_with('$') && (mqtt.auto_discovery || state.discovery.scanning()) {
        let probes = state
            .discovery
            .observe(&msg.topic, &msg.payload, &mqtt.ha_discovery_prefix, msg.received_at);
        if !probes.is_empty() {
            // Requêtes RPC aux modules Shelly : publiées sans retarder le traitement.
            let client = state.mqtt.clone();
            tokio::spawn(async move {
                for probe in probes {
                    if let Err(e) = client.publish(&probe.topic, probe.payload, 1, false).await {
                        tracing::warn!(topic = %probe.topic, erreur = %e, "requête de découverte non envoyée");
                    }
                }
            });
        }
    }
}

fn result(
    binding_id: &Uuid,
    device_id: Uuid,
    device_name: &str,
    status: BindingResultStatus,
    values: Vec<decoder::DecodedValue>,
    message: Option<String>,
    timestamp_source: Option<decoder::TsSource>,
) -> BindingResult {
    BindingResult {
        binding_id: *binding_id,
        device_id,
        device_name: device_name.to_string(),
        status,
        values,
        message,
        timestamp_source,
    }
}
