//! Validation des topics et correspondance des filtres MQTT (`+` et `#`).

/// Vérifie qu'un filtre d'abonnement est conforme à la spécification MQTT.
pub fn validate_filter(filter: &str) -> Result<(), String> {
    if filter.is_empty() {
        return Err("le topic est vide".into());
    }
    if filter.len() > 512 {
        return Err("topic trop long (512 octets maximum)".into());
    }
    if filter.contains('\0') {
        return Err("caractère nul interdit".into());
    }
    let levels: Vec<&str> = filter.split('/').collect();
    for (i, level) in levels.iter().enumerate() {
        if level.contains('#') && (*level != "#" || i != levels.len() - 1) {
            return Err("« # » doit occuper seul le dernier niveau".into());
        }
        if level.contains('+') && *level != "+" {
            return Err("« + » doit occuper seul un niveau".into());
        }
    }
    Ok(())
}

/// Vérifie qu'un nom de topic de publication ne contient pas de joker.
pub fn validate_topic_name(topic: &str) -> Result<(), String> {
    validate_filter(topic)?;
    if topic.contains('+') || topic.contains('#') {
        return Err("les jokers + et # sont interdits pour une publication".into());
    }
    Ok(())
}

/// Indique si `topic` correspond au filtre `filter`.
pub fn topic_matches(filter: &str, topic: &str) -> bool {
    // Les topics système ($SYS...) ne sont pas couverts par un joker initial.
    if topic.starts_with('$') && (filter.starts_with('+') || filter.starts_with('#')) {
        return false;
    }
    let mut f = filter.split('/');
    let mut t = topic.split('/');
    loop {
        match (f.next(), t.next()) {
            (Some("#"), _) => return true,
            (Some("+"), Some(_)) => {}
            (Some(fl), Some(tl)) if fl == tl => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_match() {
        assert!(topic_matches("ShellyHTG3/salon", "ShellyHTG3/salon"));
        assert!(!topic_matches("ShellyHTG3/salon", "ShellyHTG3/salon/status"));
        assert!(topic_matches("ShellyHTG3/extérieur", "ShellyHTG3/extérieur"));
    }

    #[test]
    fn multi_level_wildcard_matches_parent_and_children() {
        assert!(topic_matches("ShellyHTG3/salon/#", "ShellyHTG3/salon"));
        assert!(topic_matches(
            "ShellyHTG3/salon/#",
            "ShellyHTG3/salon/status/temperature:0"
        ));
        assert!(!topic_matches("ShellyHTG3/salon/#", "ShellyHTG3/salonbis"));
        assert!(!topic_matches("ShellyHTG3/salon/#", "ShellyHTG3/chambre/jumeaux"));
    }

    #[test]
    fn single_level_wildcard() {
        assert!(topic_matches("ShellyHTG3/+/jumeaux", "ShellyHTG3/chambre/jumeaux"));
        assert!(!topic_matches("ShellyHTG3/+", "ShellyHTG3/chambre/jumeaux"));
    }

    #[test]
    fn system_topics_are_not_matched_by_leading_wildcards() {
        assert!(!topic_matches("#", "$SYS/broker/uptime"));
        assert!(topic_matches("$SYS/#", "$SYS/broker/uptime"));
    }

    #[test]
    fn filter_validation() {
        assert!(validate_filter("a/+/c/#").is_ok());
        assert!(validate_filter("a/#/c").is_err());
        assert!(validate_filter("a/b#").is_err());
        assert!(validate_filter("a/b+/c").is_err());
        assert!(validate_filter("").is_err());
        assert!(validate_topic_name("a/+").is_err());
        assert!(validate_topic_name("volets/salon/set").is_ok());
    }
}
