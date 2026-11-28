use super::*;

fn map(value: Value) -> Map<String, Value> {
    value.as_object().unwrap().clone()
}

#[test]
fn sections_are_parsed_entry_by_entry() {
    let mut checks = Checks::default();
    let file = map(json!({
        "rooms": [
            { "id": Uuid::new_v4(), "name": "Salon" },
            { "name": "Sans identifiant" }
        ],
        "devices": "pas une liste"
    }));
    let rooms: Vec<RoomEntry> = parse_list(&file, "rooms", &mut checks).unwrap();
    assert_eq!(rooms.len(), 1);
    assert!(parse_list::<DeviceEntry>(&file, "devices", &mut checks).is_none());
    assert!(
        parse_list::<CameraEntry>(&file, "cameras", &mut checks).is_none(),
        "section absente"
    );
    let fields: Vec<&str> = checks.errors.iter().map(|e| e.field.as_str()).collect();
    assert_eq!(fields, ["rooms.1", "devices"]);
    assert!(checks.errors[0].message.contains("Sans identifiant"));
}

#[test]
fn final_ids_depend_on_the_mode() {
    let (a, b, c) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let current: HashMap<Uuid, String> = [(a, "A".into()), (b, "B".into())].into();
    let incoming = [b, c];
    assert_eq!(
        final_ids(&current, Some(incoming.iter()), ImportMode::Replace),
        [b, c].into()
    );
    assert_eq!(
        final_ids(&current, Some(incoming.iter()), ImportMode::Merge),
        [a, b, c].into()
    );
    assert_eq!(
        final_ids(&current, None::<std::slice::Iter<Uuid>>, ImportMode::Replace),
        [a, b].into()
    );

    let replace = summarize(&current, incoming.iter(), ImportMode::Replace);
    assert_eq!((replace.created, replace.updated, replace.deleted), (1, 1, 1));
    assert_eq!(replace.deleted_names, ["A"]);
    let merge = summarize(&current, incoming.iter(), ImportMode::Merge);
    assert_eq!((merge.created, merge.updated, merge.deleted), (1, 1, 0));
}

#[test]
fn duplicate_ids_are_reported() {
    let mut checks = Checks::default();
    let id = Uuid::new_v4();
    checks.unique_ids("rooms", [id, Uuid::new_v4(), id].into_iter());
    assert_eq!(checks.errors.len(), 1);
    assert_eq!(checks.errors[0].field, "rooms.2.id");
}

#[test]
fn automations_with_missing_devices_are_disabled() {
    let mut checks = Checks::default();
    let ctx = ValidationContext::default();
    let mut rules = vec![AutomationEntry {
        id: Uuid::new_v4(),
        name: "Alerte froid".into(),
        description: None,
        enabled: true,
        definition: json!({
            "trigger": { "type": "measurement", "device_id": Uuid::new_v4(), "kind": "temperature", "op": "<", "value": 17.0 },
            "actions": [ { "type": "log_event", "message": "froid" } ]
        }),
        min_interval_seconds: 300,
    }];
    check_automations(&mut rules, &ctx, &mut checks);
    assert!(checks.errors.is_empty(), "{:?}", checks.errors);
    assert!(!rules[0].enabled);
    assert_eq!(checks.warnings.len(), 1);
    assert!(checks.warnings[0].contains("Alerte froid"));
}

#[test]
fn plan_images_are_checked_and_missing_items_removed() {
    let mut checks = Checks::default();
    let sensor = Uuid::new_v4();
    let png = crypto::base64(b"\x89PNG\r\n\x1a\n0000");
    let mut plans = vec![
        FloorPlanEntry {
            id: Uuid::new_v4(),
            name: "Rez-de-chaussée".into(),
            sort_order: 0,
            items: vec![
                PlanItem {
                    kind: ItemKind::Device,
                    id: sensor,
                    x: 0.5,
                    y: 0.5,
                },
                PlanItem {
                    kind: ItemKind::Camera,
                    id: Uuid::new_v4(),
                    x: 0.1,
                    y: 0.1,
                },
            ],
            image: Some(PlanImage {
                content_type: "image/png".into(),
                data: png,
            }),
        },
        FloorPlanEntry {
            id: Uuid::new_v4(),
            name: "Étage".into(),
            sort_order: 1,
            items: Vec::new(),
            image: Some(PlanImage {
                content_type: "image/png".into(),
                data: crypto::base64(b"<svg></svg>"),
            }),
        },
    ];
    let images = check_floor_plans(&mut plans, &[sensor].into(), &HashSet::new(), &mut checks).unwrap();
    assert_eq!(plans[0].items.len(), 1, "caméra inconnue retirée");
    assert_eq!(images.get(&plans[0].id).map(|(t, _)| *t), Some("image/png"));
    assert_eq!(checks.errors.len(), 1);
    assert_eq!(checks.errors[0].field, "floor_plans.1.image");
    assert_eq!(checks.warnings.len(), 1);
}
