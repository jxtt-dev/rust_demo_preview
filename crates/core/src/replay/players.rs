//! Player catalog: identity observations keyed by Steam ID.
//!
//! [`PlayerCatalog`] folds identity observations into entries.

use std::collections::BTreeMap;

use rustc_hash::FxHashMap;

use super::error::{ArchiveError, ReplayError};
use crate::contract::{
    self, ComponentMap, EntityKey, Event, ObservedIdentity, PlayerCatalogEntry, PlayerComponent,
    PlayerObservation, Req, SteamId,
};
use crate::limits::MAX_COLLECTION;

/// Source of the recorder ID that a catalog starts with.
#[derive(Debug, Clone, Copy)]
enum RecorderSource {
    /// The demo header named the recorder.
    Header,
    /// The manifest named the recorder; its original source is not recorded.
    Manifest,
}

/// One identity observation extracted from an event.
struct IdentityBinding {
    /// Canonical decimal Steam ID.
    steam: u64,
    /// Display name when known.
    name: Option<String>,
    /// Bound lifetime key, or none for chat/stat-only identities.
    key: Option<EntityKey>,
}

/// Map a demo header's local client ID to a recorder Steam ID.
///
/// A zero or absent client ID is unresolved; any other ID is the recorder.
pub(crate) fn recorder_from_client(local_client_id: Option<u64>) -> Option<u64> {
    match local_client_id {
        Some(0) | None => None,
        Some(id) => Some(id),
    }
}

/// Last known identity values for one entity.
#[derive(Debug, Clone, PartialEq)]
struct Binding {
    /// Canonical decimal Steam ID when known.
    steam: Option<u64>,
    /// Display name when known.
    name: Option<String>,
}

/// Collect identity observations keyed by Steam ID.
#[derive(Debug, Default)]
pub(crate) struct PlayerCatalog {
    identities: BTreeMap<u64, Vec<PlayerObservation>>,
    bindings: FxHashMap<EntityKey, Binding>,
    last_names: FxHashMap<u64, Option<String>>,
    /// Recorder from a document, or the first inventory-derived ID when the
    /// document has none.
    pub(crate) recorder: Option<u64>,
    /// Source of [`Self::recorder`], or none when inventory supplied it.
    recorder_source: Option<RecorderSource>,
    /// Inventory-derived recorder ID that differs from [`Self::recorder`].
    recorder_disagreement: Option<u64>,
}

impl PlayerCatalog {
    /// Create a catalog with an optional recorder ID from the demo header.
    pub(crate) fn new(recorder: Option<u64>) -> Self {
        Self::with_source(recorder, RecorderSource::Header)
    }

    /// Create a catalog with a recorder ID from the manifest.
    ///
    /// The manifest records no source for the ID, so a warning names the
    /// manifest instead of the demo header.
    pub(crate) fn from_manifest(recorder: Option<u64>) -> Self {
        Self::with_source(recorder, RecorderSource::Manifest)
    }

    fn with_source(recorder: Option<u64>, source: RecorderSource) -> Self {
        Self {
            recorder,
            recorder_source: recorder.map(|_| source),
            ..Self::default()
        }
    }

    /// Observe one event, recording identity and name bindings.
    pub(crate) fn observe(&mut self, event: &Event) -> Result<(), ReplayError> {
        match event {
            Event::Remove(body) => {
                self.bindings.remove(&body.entity);
                return Ok(());
            }
            Event::Patch(body) if body.clear.contains(&contract::ComponentName::Player) => {
                self.bindings.remove(&body.entity);
            }
            _ => {}
        }
        let t_ms = event.t_ms();
        let seq = event.seq();
        // The existing recorder wins. Inventory content is only evidence, so a
        // disagreement is a coverage warning and never a hard error.
        let components: Option<&ComponentMap> = match event {
            Event::Spawn(body) => Some(&body.components),
            Event::Patch(body) => Some(&body.set),
            _ => None,
        };
        if let Some(map) = components
            && let Some(inventory) = map.inventory.as_ref()
            && inventory.main.0.is_some()
        {
            let entity = match event {
                Event::Spawn(body) => Some(body.entity),
                Event::Patch(body) => Some(body.entity),
                _ => None,
            };
            let known = map
                .player
                .as_ref()
                .and_then(|player| player.steam_id.0.map(|id| id.0))
                .or_else(|| {
                    entity
                        .and_then(|key| self.bindings.get(&key))
                        .and_then(|binding| binding.steam)
                });
            if let Some(id) = known {
                match self.recorder {
                    None => {
                        self.recorder = Some(id);
                        self.recorder_source = None;
                    }
                    Some(current) if current == id => {}
                    Some(_) => self.recorder_disagreement = Some(id),
                }
            }
        }
        // Identity binding observations.
        let Some(binding) = self.bind_identity(event) else {
            return Ok(());
        };
        self.record_observation(t_ms, seq, binding)
    }

    fn bind_identity(&mut self, event: &Event) -> Option<IdentityBinding> {
        match event {
            Event::Spawn(body) => {
                let player = body.components.player.as_ref()?;
                self.bind_player(body.entity, player)
            }
            Event::Patch(body) => {
                let player = body.set.player.as_ref()?;
                self.bind_player(body.entity, player)
            }
            Event::Chat(body) => self.bind_witness(&body.sender),
            Event::Stat(body) => self.bind_witness(&body.subject),
            _ => None,
        }
    }

    /// Binds an identity that appears only in a chat or stat record.
    fn bind_witness(&mut self, witness: &ObservedIdentity) -> Option<IdentityBinding> {
        let steam = witness.steam_id.0.as_ref()?.0;
        let name = witness.name.0.clone();
        let current = self.last_names.get(&steam).cloned().flatten();
        if self.identities.contains_key(&steam) && (name.is_none() || current == name) {
            return None;
        }
        Some(IdentityBinding {
            steam,
            name,
            key: None,
        })
    }

    /// Binds an entity identity, keeping a known Steam ID or name across events.
    ///
    /// A patch that omits the name keeps the previous name, then the last name
    /// recorded for the same Steam ID.
    fn bind_player(
        &mut self,
        entity: EntityKey,
        player: &PlayerComponent,
    ) -> Option<IdentityBinding> {
        let previous = self.bindings.get(&entity).cloned();
        let steam = player
            .steam_id
            .0
            .map(|id| id.0)
            .or_else(|| previous.as_ref().and_then(|binding| binding.steam));
        let name = player
            .name
            .0
            .clone()
            .or_else(|| previous.and_then(|binding| binding.name))
            .or_else(|| steam.and_then(|id| self.last_names.get(&id).cloned().flatten()));
        let current = Binding {
            steam,
            name: name.clone(),
        };
        if self.bindings.get(&entity) == Some(&current) {
            return None;
        }
        self.bindings.insert(entity, current);
        Some(IdentityBinding {
            steam: steam?,
            name,
            key: Some(entity),
        })
    }

    fn record_observation(
        &mut self,
        t_ms: u64,
        seq: u64,
        binding: IdentityBinding,
    ) -> Result<(), ReplayError> {
        let steam = binding.steam;
        let name = binding.name;
        let key = binding.key;
        let record = PlayerObservation {
            t_ms,
            seq,
            entity: Req(key),
            name: Req(name.clone()),
        };
        if self.identities.len() >= MAX_COLLECTION && !self.identities.contains_key(&steam) {
            return Err(
                ArchiveError::new("player catalog", "exceeds the player count limit")
                    .value(format!("{} players", self.identities.len() + 1))
                    .max(MAX_COLLECTION as u64)
                    .into(),
            );
        }
        let observations = self.identities.entry(steam).or_default();
        if observations.len() + 1 > MAX_COLLECTION {
            return Err(
                ArchiveError::new("player catalog", "exceeds the observation count limit")
                    .value(format!("{} observations", observations.len() + 1))
                    .max(MAX_COLLECTION as u64)
                    .into(),
            );
        }
        observations.push(record);
        if name.is_some() || !self.last_names.contains_key(&steam) {
            self.last_names.insert(steam, name);
        }
        Ok(())
    }

    /// Coverage warning when inventory evidence disagrees with the recorder.
    /// The earlier recorder value is kept, and the message names its source.
    pub(crate) fn recorder_warning(&self) -> Option<String> {
        let evidence = self.recorder_disagreement?;
        let held = self.recorder?;
        let source = match self.recorder_source {
            Some(RecorderSource::Header) => "Header recorder",
            Some(RecorderSource::Manifest) => "Manifest recorder",
            None => "First inventory-derived recorder",
        };
        Some(format!(
            "{source} ID {held} differs from later inventory-derived recorder ID {evidence}; the earlier value is used."
        ))
    }

    /// Take the catalog entries in numeric Steam ID order.
    pub(crate) fn into_values(self) -> Vec<PlayerCatalogEntry> {
        self.identities
            .into_iter()
            .map(|(steam, observations)| PlayerCatalogEntry {
                steam_id: SteamId(steam),
                observations,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spawn(entity: &str, steam: Option<&str>, name: Option<&str>) -> Event {
        let text = serde_json::json!({
            "tMs": 0, "seq": 0, "kind": "entity.spawn", "entity": entity,
            "components": {
                "network": {"prefabId": 42, "group": 0},
                "player": {"steamId": steam, "name": name}
            }
        });
        serde_json::from_value(text).expect("spawn decodes")
    }

    fn identify(entity: &str, steam: &str) -> Event {
        let text = serde_json::json!({
            "tMs": 1, "seq": 1, "kind": "entity.patch", "entity": entity,
            "set": {"player": {"steamId": steam, "name": null}}, "clear": []
        });
        serde_json::from_value(text).expect("patch decodes")
    }

    fn chat(seq: u64, steam: &str, name: Option<&str>) -> Event {
        let text = serde_json::json!({
            "tMs": 2, "seq": seq, "kind": "chat.message", "channel": 0,
            "sender": {"steamId": steam, "name": name}, "text": "hello"
        });
        serde_json::from_value(text).expect("chat decodes")
    }

    fn stat(seq: u64, steam: Option<&str>, name: Option<&str>) -> Event {
        let text = serde_json::json!({
            "tMs": 3, "seq": seq, "kind": "stat.event", "name": "kills",
            "subject": {"steamId": steam, "name": name},
            "value": {"type": "i64", "value": "1"}
        });
        serde_json::from_value(text).expect("stat decodes")
    }

    fn with_inventory(entity: &str, steam: &str) -> Event {
        let text = serde_json::json!({
            "tMs": 4, "seq": 2, "kind": "entity.spawn", "entity": entity,
            "components": {
                "network": {"prefabId": 42, "group": 0},
                "player": {"steamId": steam, "name": null},
                "inventory": {
                    "main": {"uid": "9007199254741001", "slots": 24, "items": []},
                    "belt": null, "wear": null
                }
            }
        });
        serde_json::from_value(text).expect("inventory spawn decodes")
    }

    #[test]
    fn pending_identity_binds_when_steam_id_arrives() {
        let mut catalog = PlayerCatalog::new(None);
        catalog
            .observe(&spawn("1:0", None, Some("Late Id")))
            .expect("pending spawn");
        assert_eq!(catalog.identities.len(), 0, "no identity before a Steam ID");
        catalog
            .observe(&identify("1:0", "9007199254741009"))
            .expect("identity patch");
        let values = catalog.into_values();
        assert_eq!(values.len(), 1);
        assert_eq!(values[0].steam_id.0, 9_007_199_254_741_009);
        assert_eq!(values[0].observations.len(), 1);
        assert_eq!(
            values[0].observations[0].name.0.as_deref(),
            Some("Late Id"),
            "the pending name binds to the arriving Steam ID"
        );
    }

    #[test]
    fn pending_identity_without_steam_id_stays_out_of_the_catalog() {
        let mut catalog = PlayerCatalog::new(None);
        catalog
            .observe(&spawn("1:0", None, Some("Nameless")))
            .expect("pending spawn");
        assert_eq!(catalog.identities.len(), 0);
        assert!(catalog.recorder.is_none());
    }

    #[test]
    fn chat_identity_joins_the_catalog_once_and_keeps_the_newest_name() {
        let mut catalog = PlayerCatalog::new(None);
        catalog
            .observe(&chat(0, "9007199254740993", None))
            .expect("nameless chat");
        catalog
            .observe(&chat(1, "9007199254740993", Some("A")))
            .expect("named chat");
        catalog
            .observe(&chat(2, "9007199254740993", Some("A")))
            .expect("repeat name");
        let values = catalog.into_values();
        assert_eq!(values.len(), 1);
        assert_eq!(values[0].observations.len(), 2, "repeat name adds no row");
        assert_eq!(
            values[0].observations[1].name.0.as_deref(),
            Some("A"),
            "the later name is recorded"
        );
        assert_eq!(values[0].observations[0].entity, Req(None));
    }

    #[test]
    fn stat_without_steam_id_records_no_identity() {
        let mut catalog = PlayerCatalog::new(None);
        catalog
            .observe(&stat(0, None, Some("Unbound")))
            .expect("nameless stat");
        assert_eq!(catalog.into_values().len(), 0);
    }

    #[test]
    fn patch_without_a_name_uses_the_last_name_for_the_steam_id() {
        let mut catalog = PlayerCatalog::new(None);
        catalog
            .observe(&spawn("1:0", Some("9007199254740993"), Some("Named")))
            .expect("named spawn");
        catalog
            .observe(&identify("2:0", "9007199254740993"))
            .expect("second entity");
        let values = catalog.into_values();
        assert_eq!(values.len(), 1);
        assert_eq!(values[0].observations.len(), 2);
        assert_eq!(
            values[0].observations[1].name.0.as_deref(),
            Some("Named"),
            "the name follows the Steam ID to a new entity"
        );
    }

    #[test]
    fn removal_drops_the_identity_binding() {
        let mut catalog = PlayerCatalog::new(None);
        catalog
            .observe(&spawn("1:0", Some("9007199254740993"), Some("Named")))
            .expect("named spawn");
        let remove = serde_json::json!({
            "tMs": 5, "seq": 3, "kind": "entity.remove", "entity": "1:0",
            "rawMode": 0, "reason": "unknown"
        });
        let remove: Event = serde_json::from_value(remove).expect("remove decodes");
        catalog.observe(&remove).expect("remove");
        catalog
            .observe(&identify("1:0", "9007199254740993"))
            .expect("identity patch after removal");
        let values = catalog.into_values();
        assert_eq!(values[0].observations.len(), 2, "no stale name binding");
        assert_eq!(
            values[0].observations[1].entity,
            Req(Some("1:0".parse().expect("key"))),
            "the patch rebinds the entity"
        );
    }

    #[test]
    fn header_recorder_wins_over_inventory_evidence() {
        let header = 9_007_199_254_740_995_u64;
        let evidence = 9_007_199_254_740_996_u64;
        let mut catalog = PlayerCatalog::new(Some(header));
        catalog
            .observe(&with_inventory("1:0", &evidence.to_string()))
            .expect("inventory evidence is a warning, not an error");
        assert_eq!(catalog.recorder, Some(header));
        let warning = catalog.recorder_warning().expect("disagreement warns");
        assert!(
            warning.contains(&header.to_string()) && warning.contains(&evidence.to_string()),
            "warning names both IDs: {warning}"
        );
    }

    #[test]
    fn manifest_recorder_warning_names_the_manifest_source() {
        let manifest = 9_007_199_254_740_995_u64;
        let evidence = 9_007_199_254_740_996_u64;
        let mut catalog = PlayerCatalog::from_manifest(Some(manifest));
        catalog
            .observe(&with_inventory("1:0", &evidence.to_string()))
            .expect("inventory evidence is a warning, not an error");
        assert_eq!(catalog.recorder, Some(manifest));
        let warning = catalog.recorder_warning().expect("disagreement warns");
        assert!(
            warning.contains("Manifest recorder") && !warning.contains("Header recorder"),
            "the warning names the real source: {warning}"
        );
    }

    #[test]
    fn inventory_evidence_resolves_an_absent_header_recorder() {
        let evidence = 9_007_199_254_740_996_u64;
        let mut catalog = PlayerCatalog::new(None);
        catalog
            .observe(&with_inventory("1:0", &evidence.to_string()))
            .expect("inventory evidence resolves");
        assert_eq!(catalog.recorder, Some(evidence));
        assert!(catalog.recorder_warning().is_none());
    }

    #[test]
    fn inventory_recorder_warning_names_the_inventory_source() {
        let first = 9_007_199_254_740_996_u64;
        let second = 9_007_199_254_740_997_u64;
        let mut catalog = PlayerCatalog::new(None);
        catalog
            .observe(&with_inventory("1:0", &first.to_string()))
            .expect("first inventory evidence");
        catalog
            .observe(&with_inventory("2:0", &second.to_string()))
            .expect("second inventory evidence");
        assert_eq!(catalog.recorder, Some(first));
        let warning = catalog.recorder_warning().expect("disagreement warns");
        assert!(
            warning.contains("First inventory-derived recorder")
                && !warning.contains("Header recorder"),
            "the warning names the real source: {warning}"
        );
        assert!(
            warning.contains(&first.to_string()) && warning.contains(&second.to_string()),
            "warning names both IDs: {warning}"
        );
    }

    #[test]
    fn recorder_from_client_treats_zero_and_absent_as_unresolved() {
        assert_eq!(recorder_from_client(None), None);
        assert_eq!(recorder_from_client(Some(0)), None);
        assert_eq!(recorder_from_client(Some(7)), Some(7));
    }
}
