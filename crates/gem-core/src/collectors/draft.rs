//! Draft picks and bans from GameRules and PlayerResource.
//! Reference: odota/parser `src/main/java/opendota/Parse.java` (pinned in CLAUDE.md).

use std::array;
use std::collections::{HashMap, HashSet, hash_map::Entry};

use super::fields::{UNCOMPUTED_SIG, as_unsigned32, read_integer, sig_mask, updated_hits_sig_with};
use crate::schema::{FieldPath, SendTableSchema};
use crate::state::entities::{Entity, EntityManager, EntityOp, resolve_field};

const RULES_CLASS: &str = "CDOTAGamerulesProxy";
const RESOURCE_CLASS: &str = "CDOTA_PlayerResource";
const HERO_PREFIX: &str = "CDOTA_Unit_Hero_";
const BAN_SLOTS: usize = 14;
/// Radiant owns slots 0..7 and Dire owns slots 7..14 of `m_BannedHeroes`.
const RADIANT_BAN_SLOTS: usize = 7;
const PICK_SLOTS: usize = 10;
/// Radiant owns slots 0..5 and Dire owns slots 5..10 of `m_SelectedHeroes`.
const RADIANT_PICK_SLOTS: usize = 5;
/// Dynamic ban vector used by All Pick / Ranked All Draft (16 initial + double-pick bans).
const NEW_BAN_SLOTS: usize = 32;
/// Sentinel written to `m_nSelectedHeroID` while an All Pick selection is still hidden.
const HIDDEN_HERO_ID: i64 = 1_000_000;
/// `DOTA_GAMEMODE_CM` (2) and `DOTA_GAMEMODE_CD` (16) record picks in `m_SelectedHeroes`.
const CAPTAIN_GAME_MODES: [i64; 2] = [2, 16];
const RADIANT: i64 = 2;
const DIRE: i64 = 3;

/// A pick or ban at the tick its slot first showed this hero.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftEvent {
    pub tick: u32,
    pub slot_index: usize,
    pub hero_id: i64,
    /// The resolved NPC name, or an empty string for an unknown hero.
    pub hero_name: String,
    pub is_pick: bool,
    /// Team number (2=Radiant, 3=Dire), or 0 for unattributed global bans (e.g. All Pick).
    pub team: i64,
}

#[derive(Debug, Default)]
struct PlayerDraftFields {
    hero_id: Option<FieldPath>,
    handle: Option<FieldPath>,
    team: Option<FieldPath>,
}

#[derive(Debug, Default)]
struct DraftFields {
    game_mode: Option<FieldPath>,
    bans: [Option<FieldPath>; BAN_SLOTS],
    picks: [Option<FieldPath>; PICK_SLOTS],
    new_bans: [Option<FieldPath>; NEW_BAN_SLOTS],
    players: [PlayerDraftFields; PICK_SLOTS],
    slots_sig: u64,
    players_sig: u64,
}

impl DraftFields {
    #[inline]
    fn watches_slots(&self, updated: &[FieldPath], path_sig: u64) -> bool {
        updated_hits_sig_with(updated, path_sig, self.slots_sig)
            && updated.iter().any(|path| {
                self.game_mode.as_ref() == Some(path)
                    || self.bans.iter().any(|f| f.as_ref() == Some(path))
                    || self.picks.iter().any(|f| f.as_ref() == Some(path))
                    || self.new_bans.iter().any(|f| f.as_ref() == Some(path))
            })
    }

    #[inline]
    fn watches_players(&self, updated: &[FieldPath], path_sig: u64) -> bool {
        updated_hits_sig_with(updated, path_sig, self.players_sig)
            && updated.iter().any(|path| {
                self.players.iter().any(|player| {
                    player.hero_id.as_ref() == Some(path) || player.handle.as_ref() == Some(path)
                })
            })
    }
}

/// Records draft assignments and resolves their hero names at the end of the replay.
#[derive(Debug)]
pub struct DraftCollector {
    catalog: HashMap<i64, String>,
    live_names: HashMap<i64, String>,
    seen: HashSet<(bool, usize, i64)>,
    seen_new_bans: HashSet<i64>,
    seen_player_picks: HashSet<i64>,
    game_mode: Option<i64>,
    has_captain_picks: bool,
    events: Vec<DraftEvent>,
    fields: DraftFields,
    pending_handle_resolve: bool,
    pending_player_picks: bool,
}

impl DraftCollector {
    /// Use the host's bundled hero IDs and NPC names as fallback names.
    #[must_use]
    pub fn new(catalog: impl IntoIterator<Item = (i32, String)>) -> Self {
        Self {
            catalog: catalog
                .into_iter()
                .map(|(id, name)| (i64::from(id), name))
                .collect(),
            live_names: HashMap::new(),
            seen: HashSet::new(),
            seen_new_bans: HashSet::new(),
            seen_player_picks: HashSet::new(),
            game_mode: None,
            has_captain_picks: false,
            events: Vec::new(),
            fields: DraftFields::default(),
            pending_handle_resolve: false,
            pending_player_picks: false,
        }
    }

    /// Bind the two classes' draft fields whenever the replay installs new send tables.
    pub fn on_schema(&mut self, schema: &SendTableSchema) {
        let rules = schema.serializer_id(RULES_CLASS);
        let resource = schema.serializer_id(RESOURCE_CLASS);
        let rule = |name: &str| resolve_field(schema, rules?, name);
        let team_data = |slot, name| {
            resolve_field(
                schema,
                resource?,
                &format!("m_vecPlayerTeamData.{slot:04}.{name}"),
            )
        };
        let player_data = |slot, name| {
            resolve_field(
                schema,
                resource?,
                &format!("m_vecPlayerData.{slot:04}.{name}"),
            )
        };
        let game_mode = rule("m_pGameRules.m_iGameMode");
        let bans: [Option<FieldPath>; BAN_SLOTS] =
            array::from_fn(|i| rule(&format!("m_pGameRules.m_BannedHeroes.{i:04}")));
        let picks: [Option<FieldPath>; PICK_SLOTS] =
            array::from_fn(|i| rule(&format!("m_pGameRules.m_SelectedHeroes.{i:04}")));
        let new_bans: [Option<FieldPath>; NEW_BAN_SLOTS] =
            array::from_fn(|i| rule(&format!("m_pGameRules.m_vecNewBannedHeroes.{i:04}")));
        let players: [PlayerDraftFields; PICK_SLOTS] = array::from_fn(|i| PlayerDraftFields {
            hero_id: team_data(i, "m_nSelectedHeroID"),
            handle: team_data(i, "m_hSelectedHero"),
            team: player_data(i, "m_iPlayerTeam"),
        });
        let slots_sig = sig_mask(
            game_mode
                .iter()
                .chain(bans.iter().flatten())
                .chain(picks.iter().flatten())
                .chain(new_bans.iter().flatten()),
        );
        let players_sig = sig_mask(
            players
                .iter()
                .flat_map(|player| player.hero_id.iter().chain(player.handle.iter())),
        );
        self.fields = DraftFields {
            game_mode,
            bans,
            picks,
            new_bans,
            players,
            slots_sig,
            players_sig,
        };
    }

    /// Poll assignments through the start tick and keep resolving hero handles afterward.
    pub fn on_entity(
        &mut self,
        tick: u32,
        game_start_tick: Option<u32>,
        manager: &EntityManager,
        entity: &Entity,
        op: EntityOp,
    ) {
        self.on_entity_with_sig(tick, game_start_tick, manager, entity, op, UNCOMPUTED_SIG);
    }

    pub(super) fn on_entity_with_sig(
        &mut self,
        tick: u32,
        game_start_tick: Option<u32>,
        manager: &EntityManager,
        entity: &Entity,
        op: EntityOp,
        path_sig: u64,
    ) {
        if op.has(EntityOp::DELETED) {
            return;
        }
        match entity.class_name.as_ref() {
            RULES_CLASS
                if game_start_tick.is_none_or(|start| tick <= start)
                    && (op != EntityOp::UPDATED
                        || entity.state.updated_paths().is_none_or(|updated| {
                            self.fields.watches_slots(updated, path_sig)
                        })) =>
            {
                self.observe_slots(tick, entity);
            }
            RESOURCE_CLASS
                if op != EntityOp::UPDATED
                    || self.pending_handle_resolve
                    || (self.pending_player_picks && self.game_mode.is_some())
                    || entity
                        .state
                        .updated_paths()
                        .is_none_or(|updated| self.fields.watches_players(updated, path_sig)) =>
            {
                if game_start_tick.is_none_or(|start| tick <= start) {
                    if self.uses_player_picks() {
                        self.observe_player_picks(tick, entity);
                        self.pending_player_picks = false;
                    } else {
                        self.pending_player_picks = self.game_mode.is_none();
                    }
                } else {
                    self.pending_player_picks = false;
                }
                self.observe_handles(manager, entity);
            }
            _ => {}
        }
    }

    #[inline]
    fn uses_player_picks(&self) -> bool {
        !self.has_captain_picks
            && matches!(
                self.game_mode,
                Some(mode) if mode > 0 && !CAPTAIN_GAME_MODES.contains(&mode)
            )
    }

    fn observe_slots(&mut self, tick: u32, entity: &Entity) {
        if let Some(mode) = read_integer(entity, &self.fields.game_mode).filter(|mode| *mode > 0) {
            self.game_mode = Some(mode);
        }

        // Captains Mode / Captains Draft slots are partitioned by team rather than
        // turn order: Radiant owns the lower half, Dire owns the upper half. Reading
        // m_iActiveTeam fails because it flips to the next team on the same tick and
        // only reflects the current turn for slots pre-populated at replay start.
        for (slot_index, field) in self.fields.bans.iter().enumerate() {
            let Some(hero_id) = read_integer(entity, field).filter(|id| *id > 0) else {
                continue;
            };
            if self.seen.insert((false, slot_index, hero_id)) {
                let team = if slot_index < RADIANT_BAN_SLOTS {
                    RADIANT
                } else {
                    DIRE
                };
                self.events.push(DraftEvent {
                    tick,
                    slot_index,
                    hero_id,
                    hero_name: String::new(),
                    is_pick: false,
                    team,
                });
            }
        }

        for (slot_index, field) in self.fields.picks.iter().enumerate() {
            let Some(hero_id) = read_integer(entity, field).filter(|id| *id > 0) else {
                continue;
            };
            if self.seen.insert((true, slot_index, hero_id)) {
                self.has_captain_picks = true;
                let team = if slot_index < RADIANT_PICK_SLOTS {
                    RADIANT
                } else {
                    DIRE
                };
                self.events.push(DraftEvent {
                    tick,
                    slot_index,
                    hero_id,
                    hero_name: String::new(),
                    is_pick: true,
                    team,
                });
            }
        }

        // All Pick / Ranked All Draft bans live in m_vecNewBannedHeroes and are
        // global/unattributed in the replay stream (team = 0).
        for (slot_index, field) in self.fields.new_bans.iter().enumerate() {
            let Some(hero_id) =
                read_integer(entity, field).filter(|id| *id > 0 && *id < HIDDEN_HERO_ID)
            else {
                continue;
            };
            if self.seen_new_bans.insert(hero_id) {
                self.events.push(DraftEvent {
                    tick,
                    slot_index,
                    hero_id,
                    hero_name: String::new(),
                    is_pick: false,
                    team: 0,
                });
            }
        }
    }

    fn observe_player_picks(&mut self, tick: u32, entity: &Entity) {
        for (slot_index, player) in self.fields.players.iter().enumerate() {
            let Some(hero_id) =
                read_integer(entity, &player.hero_id).filter(|id| *id > 0 && *id < HIDDEN_HERO_ID)
            else {
                continue;
            };
            if self.seen_player_picks.insert(hero_id) {
                let team = match read_integer(entity, &player.team) {
                    Some(team @ (RADIANT | DIRE)) => team,
                    _ if slot_index < RADIANT_PICK_SLOTS => RADIANT,
                    _ => DIRE,
                };
                self.events.push(DraftEvent {
                    tick,
                    slot_index,
                    hero_id,
                    hero_name: String::new(),
                    is_pick: true,
                    team,
                });
            }
        }
    }

    fn observe_handles(&mut self, manager: &EntityManager, entity: &Entity) {
        let mut pending = false;
        for player in &self.fields.players {
            let Some(id) =
                read_integer(entity, &player.hero_id).filter(|id| *id > 0 && *id < HIDDEN_HERO_ID)
            else {
                continue;
            };
            let Entry::Vacant(entry) = self.live_names.entry(id) else {
                continue;
            };
            let ending = player
                .handle
                .as_ref()
                .and_then(|path| entity.state.get(path))
                .and_then(as_unsigned32)
                .and_then(|handle| manager.find_by_handle(handle))
                .and_then(|hero| hero.class_name.strip_prefix(HERO_PREFIX));
            if let Some(ending) = ending {
                entry.insert(npc_name(ending, &self.catalog));
            } else {
                pending = true;
            }
        }
        self.pending_handle_resolve = pending;
    }

    /// Return events in detection order with final live names taking precedence over the catalog.
    #[must_use]
    pub fn finish(mut self) -> Vec<DraftEvent> {
        for event in &mut self.events {
            if let Some(name) = self
                .live_names
                .get(&event.hero_id)
                .or_else(|| self.catalog.get(&event.hero_id))
            {
                event.hero_name.clone_from(name);
            }
        }
        self.events
    }
}

fn npc_name(ending: &str, catalog: &HashMap<i64, String>) -> String {
    let direct = format!("npc_dota_hero_{}", ending.to_lowercase());
    if catalog.values().any(|name| *name == direct) {
        return direct;
    }

    // OpenDota also tries an underscore before each ASCII capital, including the first.
    let mut separated = String::from("npc_dota_hero");
    for letter in ending.chars() {
        if letter.is_ascii_uppercase() {
            separated.push('_');
        }
        separated.push(letter);
    }
    let separated = separated.to_lowercase();
    if catalog.values().any(|name| *name == separated) {
        separated
    } else {
        direct
    }
}

#[cfg(test)]
mod tests;
