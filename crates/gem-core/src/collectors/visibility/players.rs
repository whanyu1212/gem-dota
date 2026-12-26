//! Canonical hero handles only. The PlayerResource row scan follows OpenDota's Parse.java.

use std::collections::HashMap;

use super::{Entity, EntityOp, FieldPath, Identity, SendTableSchema};
use crate::collectors::fields::{
    UNCOMPUTED_SIG, as_unsigned32, read_integer, sig_mask, updated_hits_sig_with,
};
use crate::schema::SerializerId;
use crate::state::entities::{EntityManager, resolve_field};

pub(in crate::collectors) const PLAYERS: usize = 10;
pub(in crate::collectors) const HERO_PREFIX: &str = "CDOTA_Unit_Hero_";
const RESOURCE_ROWS: usize = 30;
const DIRECT_CONTROLLERS: usize = 32;
const NULL_HANDLE: u32 = 0xff_ffff;

#[derive(Default)]
struct ResourceRow {
    team: Option<FieldPath>,
    team_slot: Option<FieldPath>,
    hero: Option<FieldPath>,
}

#[derive(Default, Clone, Copy)]
struct ControllerBinding {
    live_identity: Option<Identity>,
    assigned_hero: Option<u32>,
}

#[derive(Default)]
struct ControllerPaths {
    serializer: Option<SerializerId>,
    assigned_hero: Option<FieldPath>,
    player_id: [Option<FieldPath>; 2],
    update_sig: u64,
}

impl ControllerPaths {
    fn resolve(schema: &SendTableSchema, serializer: Option<SerializerId>) -> Self {
        let field = |name: &str| resolve_field(schema, serializer?, name);
        let assigned_hero = field("m_hAssignedHero");
        let player_id = [field("m_nPlayerID"), field("m_iPlayerID")];
        let update_sig = sig_mask(assigned_hero.iter().chain(player_id.iter().flatten()));
        Self {
            serializer,
            assigned_hero,
            player_id,
            update_sig,
        }
    }

    #[inline]
    fn watches_update(&self, entity: &Entity, path_sig: u64) -> bool {
        let Some(updated) = entity.state.updated_paths() else {
            return true;
        };
        if !updated_hits_sig_with(updated, path_sig, self.update_sig) {
            return false;
        }
        updated.iter().any(|path| {
            self.assigned_hero.as_ref() == Some(path)
                || self.player_id[0].as_ref() == Some(path)
                || self.player_id[1].as_ref() == Some(path)
        })
    }
}

pub(in crate::collectors) struct CanonicalHeroes {
    controllers: [Option<ControllerBinding>; DIRECT_CONTROLLERS],
    extra_controllers: HashMap<usize, ControllerBinding>,
    controller_slots: Vec<Option<(u32, Option<usize>)>>,
    controller_paths: ControllerPaths,
    resource_handle: Option<u32>,
    resource_handles: [Option<u32>; RESOURCE_ROWS],
    resource_indices: Option<[usize; PLAYERS]>,
    team_slots: [Option<usize>; PLAYERS],
    // Only a complete, current scan can establish team ownership for timers.
    current_teams: [u8; PLAYERS],
    rows: [ResourceRow; RESOURCE_ROWS],
    generation: u64,
}

impl Default for CanonicalHeroes {
    fn default() -> Self {
        Self {
            controllers: [None; DIRECT_CONTROLLERS],
            extra_controllers: HashMap::new(),
            controller_slots: Vec::new(),
            controller_paths: ControllerPaths::default(),
            resource_handle: None,
            resource_handles: [None; RESOURCE_ROWS],
            resource_indices: None,
            team_slots: [None; PLAYERS],
            current_teams: [0; PLAYERS],
            rows: std::array::from_fn(|_| ResourceRow::default()),
            generation: 0,
        }
    }
}

impl CanonicalHeroes {
    #[inline]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn on_schema(&mut self, schema: &SendTableSchema) {
        let serializer = schema.serializer_id("CDOTA_PlayerResource");
        let field = |name: String| resolve_field(schema, serializer?, &name);
        self.rows = std::array::from_fn(|row| ResourceRow {
            team: field(format!("m_vecPlayerData.{row:04}.m_iPlayerTeam")),
            team_slot: field(format!("m_vecPlayerTeamData.{row:04}.m_iTeamSlot")),
            hero: field(format!("m_vecPlayerTeamData.{row:04}.m_hSelectedHero")),
        });
        let controller = schema.serializer_id("CDOTAPlayerController");
        self.controller_paths = ControllerPaths::resolve(schema, controller);
        self.controller_slots.clear();
        self.resource_handle = None;
        self.current_teams.fill(0);
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn observe_resource(&mut self, entity: &Entity, op: EntityOp) {
        if op.has(EntityOp::DELETED) {
            self.resource_handle = None;
            self.resource_handles.fill(None);
            self.current_teams.fill(0);
            self.generation = self.generation.wrapping_add(1);
            return;
        }
        self.resource_handle = Some(entity.handle());
        let valid = self.rows.iter().enumerate().filter_map(|(index, row)| {
            let team_slot = usize::try_from(read_integer(entity, &row.team_slot)?).ok()?;
            let team @ (2 | 3) = read_integer(entity, &row.team)? else {
                return None;
            };
            Some((index, team_slot, team as u8))
        });
        let mut indices = [RESOURCE_ROWS; PLAYERS];
        let mut changed = false;
        let mut teams = [0; PLAYERS];
        for (pid, (index, slot, team)) in valid.take(PLAYERS).enumerate() {
            teams[pid] = team;
            indices[pid] = index;
            if self.team_slots[pid] != Some(slot) {
                self.team_slots[pid] = Some(slot);
                changed = true;
            }
        }
        // Partial scans refresh team slots but retain the last complete resource remap.
        if indices[PLAYERS - 1] == RESOURCE_ROWS {
            teams.fill(0);
        } else if self.resource_indices != Some(indices) {
            self.resource_indices = Some(indices);
            changed = true;
        }
        if self.current_teams != teams {
            self.current_teams = teams;
            changed = true;
        }
        let next_handles: [Option<u32>; RESOURCE_ROWS] = std::array::from_fn(|index| {
            entity
                .state
                .get(self.rows[index].hero.as_ref()?)
                .and_then(as_unsigned32)
                .filter(|&value| value != NULL_HANDLE)
        });
        if self.resource_handles != next_handles {
            self.resource_handles = next_handles;
            changed = true;
        }
        if changed {
            self.generation = self.generation.wrapping_add(1);
        }
    }

    #[inline]
    fn controller_binding(&self, slot: usize) -> Option<&ControllerBinding> {
        if slot < DIRECT_CONTROLLERS {
            self.controllers[slot].as_ref()
        } else {
            self.extra_controllers.get(&slot)
        }
    }

    fn insert_controller(
        &mut self,
        slot: usize,
        binding: ControllerBinding,
    ) -> Option<ControllerBinding> {
        if slot < DIRECT_CONTROLLERS {
            self.controllers[slot].replace(binding)
        } else {
            self.extra_controllers.insert(slot, binding)
        }
    }

    fn remove_controller(&mut self, slot: usize) -> Option<ControllerBinding> {
        if slot < DIRECT_CONTROLLERS {
            self.controllers[slot].take()
        } else {
            self.extra_controllers.remove(&slot)
        }
    }

    #[inline]
    fn cached_slot(&self, identity: Identity) -> Option<Option<usize>> {
        self.controller_slots
            .get(identity.0 as usize)
            .and_then(Option::as_ref)
            .filter(|(serial, _)| *serial == identity.1)
            .map(|(_, slot)| *slot)
    }

    fn set_cached_slot(&mut self, identity: Identity, slot: Option<usize>) {
        let idx = identity.0 as usize;
        if idx >= self.controller_slots.len() {
            self.controller_slots.resize(idx + 1, None);
        }
        self.controller_slots[idx] = Some((identity.1, slot));
    }

    fn clear_cached_slot(&mut self, identity: Identity) {
        if let Some(entry) = self.controller_slots.get_mut(identity.0 as usize) {
            if entry.is_some_and(|(serial, _)| serial == identity.1) {
                *entry = None;
            }
        }
    }

    /// Observe one player controller update and return `(player_slot, binding_changed)`.
    pub fn observe_controller(
        &mut self,
        schema: &SendTableSchema,
        entity: &Entity,
        op: EntityOp,
    ) -> (Option<usize>, bool) {
        self.observe_controller_with_sig(schema, entity, op, UNCOMPUTED_SIG)
    }

    pub(in crate::collectors) fn observe_controller_with_sig(
        &mut self,
        schema: &SendTableSchema,
        entity: &Entity,
        op: EntityOp,
        path_sig: u64,
    ) -> (Option<usize>, bool) {
        if entity.serializer != self.controller_paths.serializer {
            self.controller_paths = ControllerPaths::resolve(schema, entity.serializer);
        }
        let identity = (entity.index, entity.serial);
        if op == EntityOp::UPDATED && !self.controller_paths.watches_update(entity, path_sig) {
            if let Some(cached_slot) = self.cached_slot(identity) {
                let owns_slot = cached_slot.is_none_or(|s| {
                    self.controller_binding(s)
                        .is_some_and(|b| b.live_identity == Some(identity))
                });
                if owns_slot {
                    return (cached_slot, false);
                }
            }
        }
        let handle = self
            .controller_paths
            .assigned_hero
            .as_ref()
            .and_then(|path| entity.state.get(path))
            .and_then(as_unsigned32)
            .filter(|&h| h != NULL_HANDLE);
        let mut changed = false;
        // Multiple logical slots can temporarily reference the same controller as
        // its player ID changes. All such references observe its current handle.
        for binding in self
            .controllers
            .iter_mut()
            .flatten()
            .chain(self.extra_controllers.values_mut())
        {
            if binding.live_identity != Some(identity) {
                continue;
            }
            if op.has(EntityOp::CREATED) {
                // A create allocates a new entity even when both wire IDs are
                // reused. Existing slots retain the old object's final handle.
                binding.live_identity = None;
                changed = true;
            } else if binding.assigned_hero != handle {
                binding.assigned_hero = handle;
                changed = true;
            }
        }
        let slot = self
            .controller_paths
            .player_id
            .iter()
            .filter_map(|path| read_integer(entity, path))
            .find(|id| *id >= 0)
            .and_then(|id| usize::try_from(id).ok());
        if op.has(EntityOp::DELETED) {
            self.clear_cached_slot(identity);
            if let Some(slot) = slot {
                changed |= self.remove_controller(slot).is_some();
            }
        } else {
            // An earlier slot can retain this binding even when the current
            // player ID changed away and then back.
            changed |= self.cached_slot(identity).is_some_and(|old| old != slot);
            self.set_cached_slot(identity, slot);
            if let Some(slot) = slot {
                let prev = self.insert_controller(
                    slot,
                    ControllerBinding {
                        live_identity: Some(identity),
                        assigned_hero: handle,
                    },
                );
                if prev
                    .is_none_or(|b| b.live_identity != Some(identity) || b.assigned_hero != handle)
                {
                    changed = true;
                }
            }
        }
        if changed {
            self.generation = self.generation.wrapping_add(1);
        }
        (slot, changed)
    }

    fn live_controller(
        &self,
        manager: &EntityManager,
        player: usize,
    ) -> Option<&ControllerBinding> {
        let binding = self.controller_binding(player)?;
        let identity = binding.live_identity?;
        let entity = manager.find(identity.0)?;
        (entity.active
            && entity.serial == identity.1
            && entity.class_name.as_ref() == "CDOTAPlayerController"
            && self.cached_slot(identity) == Some(Some(player)))
        .then_some(binding)
    }

    // The economy sampler can retain a partial mapping or fall back to raw
    // row numbers. Neither establishes a selected hero for ownership.
    pub(super) fn current_selection(&self, player: usize) -> Option<u32> {
        if self.current_teams[player] == 0 {
            return None;
        }
        self.resource_handles[self.resource_indices?[player]]
    }

    /// Bind an observation to a live, complete resource scan, never a fallback row.
    pub(in crate::collectors) fn selected_row(
        &self,
        manager: &EntityManager,
        player: usize,
        handle: u32,
    ) -> Option<(u32, usize, usize)> {
        let team_slot = self.observed_team_slot(player, 2 + (player / 5) as i64)?;
        let resource = self.resource_handle?;
        let entity = manager.find_by_handle(resource)?;
        (entity.active
            && entity.class_name.as_ref() == "CDOTA_PlayerResource"
            && self.current_selection(player) == Some(handle))
        .then_some((resource, self.resource_index(player), team_slot))
    }

    fn unit_claims<'a>(
        &'a self,
        manager: &'a EntityManager,
    ) -> impl Iterator<Item = (Option<u32>, Option<u32>)> + 'a {
        let resource = self
            .resource_handle
            .and_then(|h| manager.find_by_handle(h))
            .is_some_and(|e| e.active && e.class_name.as_ref() == "CDOTA_PlayerResource");
        (0..PLAYERS).map(move |p| {
            let assigned = self
                .live_controller(manager, p)
                .and_then(|b| b.assigned_hero);
            let selected = resource.then(|| self.current_selection(p)).flatten();
            (assigned, selected)
        })
    }

    /// Require a unique live claim even when an old controller binding is retained.
    pub(in crate::collectors) fn movement_handles(
        &self,
        manager: &EntityManager,
    ) -> [Option<u32>; PLAYERS] {
        let mut claims = self.unit_claims(manager);
        let pairs: [_; PLAYERS] = std::array::from_fn(|_| claims.next().unwrap_or_default());
        std::array::from_fn(|p| {
            let handle = pairs[p].0.or(pairs[p].1)?;
            (unique_claim(pairs.iter().copied(), handle) == Some(p)).then_some(handle)
        })
    }

    pub(in crate::collectors) fn is_assigned(&self, manager: &EntityManager, handle: u32) -> bool {
        self.unit_claims(manager)
            .any(|(a, b)| a == Some(handle) || b == Some(handle))
    }

    /// Resolve only live, unambiguous controller or canonical hero ownership.
    pub(in crate::collectors) fn unit_owner(
        &self,
        manager: &EntityManager,
        handle: u32,
    ) -> Option<usize> {
        let owner = manager.find_by_handle(handle).filter(|e| e.active)?;
        if owner.class_name.as_ref() == "CDOTAPlayerController" {
            let identity = (owner.index, owner.serial);
            let player = self.cached_slot(identity)??;
            return (player < PLAYERS
                && self.live_controller(manager, player)?.live_identity == Some(identity))
            .then_some(player);
        }
        if !owner.class_name.starts_with(HERO_PREFIX) {
            return None;
        }
        unique_claim(self.unit_claims(manager), handle)
    }

    pub fn resource_indices(&self) -> Option<[usize; PLAYERS]> {
        self.resource_indices
    }

    pub fn resource_index(&self, pid: usize) -> usize {
        self.resource_indices
            .as_ref()
            .and_then(|rows| rows.get(pid))
            .copied()
            .unwrap_or(pid)
    }

    /// Require an observed resource mapping for timers. The economy sampler's
    /// pid % 5 fallback could otherwise expose a different player's deadline.
    pub(in crate::collectors) fn observed_team_slot(&self, pid: usize, team: i64) -> Option<usize> {
        if !matches!(team, 2 | 3) || i64::from(*self.current_teams.get(pid)?) != team {
            return None;
        }
        self.team_slots[pid].filter(|&slot| slot < 5)
    }

    pub fn team_slot(&self, pid: usize) -> usize {
        self.team_slots
            .get(pid)
            .copied()
            .flatten()
            .unwrap_or(pid % 5)
    }

    #[inline]
    pub fn handle(&self, slot: usize) -> Option<u32> {
        self.controller_binding(slot)
            .and_then(|binding| binding.assigned_hero)
            .or_else(|| {
                self.resource_handles
                    .get(self.resource_index(slot))
                    .copied()
                    .flatten()
            })
    }

    #[inline]
    pub fn hero<'a>(&self, manager: &'a EntityManager, slot: usize) -> Option<&'a Entity> {
        let hero = manager.find_by_handle(self.handle(slot)?)?;
        hero.class_name.starts_with(HERO_PREFIX).then_some(hero)
    }
}

/// Any contradictory claim for this hero invalidates its attribution.
fn unique_claim(
    claims: impl Iterator<Item = (Option<u32>, Option<u32>)>,
    handle: u32,
) -> Option<usize> {
    let mut player = None;
    for (p, (assigned, selected)) in claims.enumerate() {
        if assigned != Some(handle) && selected != Some(handle) {
            continue;
        }
        if player.is_some() || matches!((assigned,selected),(Some(a),Some(b)) if a!=b) {
            return None;
        }
        player = Some(p);
    }
    player
}

#[cfg(test)]
#[test]
fn contradictory_assignments_are_ambiguous() {
    for (claims, expected) in [
        ([(Some(3), Some(3)), (None, None)], Some(0)),
        ([(Some(3), Some(4)), (None, Some(3))], None),
        ([(Some(3), None), (None, Some(3))], None),
        ([(Some(5), Some(4)), (None, Some(3))], Some(1)),
    ] {
        assert_eq!(unique_claim(claims.into_iter(), 3), expected);
    }
}
