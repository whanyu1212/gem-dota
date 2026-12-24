//! Source 2 entity slots, class baselines and packet-ordered lifecycle notifications.

mod error;
mod fields;

use std::collections::HashMap;
use std::sync::Arc;

use crate::binary::{BinaryError, BitReader};
use crate::proto::{CDemoClassInfo, CsvcMsgPacketEntities, CsvcMsgServerInfo};
use crate::schema::{FieldReader, FieldState, FieldValue, SendTableSchema, SerializerId};

use super::string_table::StringTables;
pub use error::EntityError;
pub use fields::{EntityFieldFilter, resolve_field};

pub(crate) const INDEX_BITS: u32 = 14;
const SLOT_COUNT: usize = 1 << INDEX_BITS;
pub(crate) const SLOT_MASK: u32 = (1 << INDEX_BITS) - 1;

/// The lifecycle operation flags emitted for one packet entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EntityOp(u8);

impl EntityOp {
    /// No lifecycle change.
    pub const NONE: Self = Self(0);
    /// The slot received a new entity.
    pub const CREATED: Self = Self(1);
    /// The entity received a delta.
    pub const UPDATED: Self = Self(2);
    /// The entity was removed from its slot.
    pub const DELETED: Self = Self(4);
    /// The entity entered the active set.
    pub const ENTERED: Self = Self(8);
    /// The entity left the active set.
    pub const LEFT: Self = Self(16);
    /// A newly created entity entered the active set.
    pub const CREATED_ENTERED: Self = Self(Self::CREATED.0 | Self::ENTERED.0);
    /// An existing entity re-entered and received a delta.
    pub const UPDATED_ENTERED: Self = Self(Self::UPDATED.0 | Self::ENTERED.0);
    /// An active entity left and was removed from its slot.
    pub const DELETED_LEFT: Self = Self(Self::DELETED.0 | Self::LEFT.0);

    /// The flag mask used by the Python entity callbacks.
    #[must_use]
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Whether any bit overlaps the supplied operation.
    #[must_use]
    pub const fn has(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }
}

/// A materialized entity and the field state decoded for its current serial.
#[derive(Debug)]
#[non_exhaustive]
pub struct Entity {
    /// Slot in the 14-bit entity index space.
    pub index: u32,
    /// Serial identifying this occupant of the slot.
    pub serial: u32,
    /// Class ID from the class-info message.
    pub class_id: i32,
    /// Network name of the class at creation time.
    pub class_name: Arc<str>,
    /// Root serializer in the manager's send tables, when present.
    pub serializer: Option<SerializerId>,
    /// Whether the entity is active. A delete callback sees its last active state.
    pub active: bool,
    /// Decoded fields, including the paths of the most recent update.
    pub state: FieldState,
}

impl Entity {
    /// Full Source 2 identity, including the serial of this slot occupant.
    pub(crate) fn handle(&self) -> u32 {
        (self.serial << INDEX_BITS) | self.index
    }

    /// Read a dotted field name using the manager's schema.
    #[must_use]
    pub fn get(&self, schema: &SendTableSchema, name: &str) -> Option<&FieldValue> {
        self.state
            .get(&resolve_field(schema, self.serializer?, name)?)
    }
}

#[derive(Debug)]
struct Class {
    name: Arc<str>,
    serializer: Option<SerializerId>,
}

/// Owns the entity state and class baselines for one replay's send tables.
#[derive(Debug)]
pub struct EntityManager {
    schema: SendTableSchema,
    classes: HashMap<i32, Class>,
    baselines: HashMap<i32, Vec<u8>>,
    slots: Vec<Option<Box<Entity>>>,
    slot_epoch: u64,
    fields: FieldReader,
    class_info_ready: bool,
    full_packet_seen: bool,
    packet_sequence: u64,
    class_id_size: u32,
    game_build: i32,
}

impl EntityManager {
    /// Start tracking entities for a set of send tables.
    #[must_use]
    pub fn new(schema: SendTableSchema) -> Self {
        Self {
            schema,
            classes: HashMap::new(),
            baselines: HashMap::new(),
            slots: Vec::new(),
            slot_epoch: 0,
            fields: FieldReader::new(),
            class_info_ready: false,
            full_packet_seen: false,
            packet_sequence: 0,
            class_id_size: 0,
            game_build: 0,
        }
    }

    /// Send tables used to resolve the entities' field names.
    #[must_use]
    pub fn schema(&self) -> &SendTableSchema {
        &self.schema
    }

    /// Changes when server info resets all slots without per-entity callbacks.
    pub(crate) fn slot_epoch(&self) -> u64 {
        self.slot_epoch
    }

    /// Number of bits consumed by the class ID in each create command.
    #[must_use]
    pub fn class_id_size(&self) -> u32 {
        self.class_id_size
    }

    /// Latest build identified in the server's game directory, or zero if unknown.
    #[must_use]
    pub fn game_build(&self) -> i32 {
        self.game_build
    }

    /// Set the wire class width and initialize the full entity slot space.
    ///
    /// # Errors
    /// Returns an error if the server's class count is zero or negative.
    pub fn on_server_info(&mut self, msg: &CsvcMsgServerInfo) -> Result<(), EntityError> {
        let count = msg.max_classes();
        let width = count
            .checked_ilog2()
            .ok_or(EntityError::ClassCount(count))?
            + 1;
        self.class_id_size = width;
        self.slot_epoch = self.slot_epoch.wrapping_add(1);
        self.packet_sequence = 0;
        self.slots.clear();
        self.slots.resize_with(SLOT_COUNT, || None);
        let build = game_build_from_game_dir(msg.game_dir());
        if build != 0 {
            self.game_build = build;
        }
        Ok(())
    }

    /// Link the network classes to their serializers and import known baselines.
    pub fn on_class_info(&mut self, msg: &CDemoClassInfo, tables: &StringTables) {
        for class in &msg.classes {
            let name = class.network_name();
            self.classes.insert(
                class.class_id(),
                Class {
                    name: Arc::from(name),
                    serializer: self.schema.serializer_id(name),
                },
            );
        }
        self.class_info_ready = true;
        self.on_baseline_updated(tables);
    }

    /// Import the current numeric entries of the instancebaseline string table.
    pub fn on_baseline_updated(&mut self, tables: &StringTables) {
        if !self.class_info_ready {
            return;
        }
        if let Some(table) = tables.by_name("instancebaseline") {
            for entry in table.entries() {
                if let Ok(id) = entry.key.trim().parse::<i32>() {
                    self.baselines
                        .entry(id)
                        .or_default()
                        .clone_from(&entry.value);
                }
            }
        }
    }

    /// Apply each entry and notify the observer before reading the next entry.
    ///
    /// Only the first full packet is applied. A failed entry produces no notification.
    /// Earlier entries and state writes made before the failure remain visible.
    ///
    /// # Errors
    /// Returns an error for corrupt wire data, missing classes or baselines, and
    /// invalid entity slot transitions.
    pub fn on_packet_entities(
        &mut self,
        msg: &CsvcMsgPacketEntities,
        mut notify: impl FnMut(&Entity, EntityOp),
    ) -> Result<(), EntityError> {
        self.try_on_packet_entities(msg, |_, entity, op, _| {
            notify(entity, op);
            Ok(())
        })
    }

    pub(crate) fn try_on_packet_entities<E: From<EntityError>>(
        &mut self,
        msg: &CsvcMsgPacketEntities,
        notify: impl FnMut(&EntityManager, &Entity, EntityOp, Option<Box<Entity>>) -> Result<(), E>,
    ) -> Result<(), E> {
        self.try_on_packet_entities_raw(
            msg.updated_entries(),
            msg.legacy_is_delta(),
            msg.entity_data(),
            notify,
        )
    }

    pub(crate) fn try_on_packet_entities_raw<E: From<EntityError>>(
        &mut self,
        updated_entries: i32,
        legacy_is_delta: bool,
        entity_data: &[u8],
        mut notify: impl FnMut(&EntityManager, &Entity, EntityOp, Option<Box<Entity>>) -> Result<(), E>,
    ) -> Result<(), E> {
        if !legacy_is_delta && std::mem::replace(&mut self.full_packet_seen, true) {
            return Ok(());
        }
        let mut reader = BitReader::new(entity_data);
        let mut next_index = 0_u64;
        for entry in 0..updated_entries {
            let (offset, command) = Command::read(&mut reader, self.class_id_size)
                .map_err(|source| EntityError::Header { entry, source })?;
            let index = next_index + u64::from(offset);
            if index >= self.slots.len() as u64 {
                return Err(EntityError::SlotIndex(index).into());
            }
            next_index = index + 1;
            let index = index as u32;
            let (op, displaced) = match command {
                Command::Create { class_id, serial } => {
                    let displaced = self.create(index, class_id, serial, &mut reader)?;
                    (EntityOp::CREATED_ENTERED, displaced)
                }
                Command::Update => {
                    let entity = self.slots[index as usize]
                        .as_deref_mut()
                        .ok_or(EntityError::MissingUpdate(index))?;
                    let was_active = std::mem::replace(&mut entity.active, true);
                    read_entity_fields(
                        &mut self.fields,
                        &self.schema,
                        entity,
                        &mut reader,
                        "delta",
                    )?;
                    let op = if was_active {
                        EntityOp::UPDATED
                    } else {
                        EntityOp::UPDATED_ENTERED
                    };
                    (op, None)
                }
                Command::Leave | Command::Delete => {
                    let slot = &mut self.slots[index as usize];
                    let entity = slot
                        .as_deref_mut()
                        .ok_or(EntityError::MissingLeave(index))?;
                    if !entity.active {
                        return Err(EntityError::AlreadyInactive {
                            index,
                            name: entity.class_name.clone(),
                        }
                        .into());
                    }
                    if matches!(command, Command::Delete) {
                        let entity = slot.take().expect("the active entity was present above");
                        notify(self, &entity, EntityOp::DELETED_LEFT, None)?;
                        continue;
                    }
                    entity.active = false;
                    (EntityOp::LEFT, None)
                }
            };
            let entity = self
                .find(index)
                .expect("the applied operation retained its slot");
            notify(self, entity, op, displaced)?;
        }
        self.packet_sequence += 1;
        Ok(())
    }

    /// Counts applied entity packets, including empty deltas but excluding redundant full frames.
    pub(crate) fn packet_sequence(&self) -> u64 {
        self.packet_sequence
    }

    fn create(
        &mut self,
        index: u32,
        class_id: i32,
        serial: u32,
        reader: &mut BitReader<'_>,
    ) -> Result<Option<Box<Entity>>, EntityError> {
        let class = self
            .classes
            .get(&class_id)
            .ok_or(EntityError::UnknownClass { index, class_id })?;
        let slot = &mut self.slots[index as usize];
        let displaced = slot.take();
        let initial_cap = class
            .serializer
            .and_then(|id| self.schema.serializers().get(id.index()))
            .map_or(8, |serializer| {
                (serializer.fields.len() + 1)
                    .max(8)
                    .next_power_of_two()
                    .min(512)
            });
        let entity = slot.insert(Box::new(Entity {
            index,
            serial,
            class_id,
            class_name: class.name.clone(),
            serializer: class.serializer,
            active: true,
            state: FieldState::with_capacity(initial_cap),
        }));
        let baseline =
            self.baselines
                .get(&class_id)
                .ok_or_else(|| EntityError::MissingBaseline {
                    index,
                    class_id,
                    name: class.name.clone(),
                })?;
        // The creation delta overwrites `updated_paths` on success or value error;
        // if delta path decoding fails instead, restore baseline paths below.
        read_entity_baseline_fields(
            &mut self.fields,
            &self.schema,
            entity,
            &mut BitReader::new(baseline),
        )?;
        if let Err(err) =
            read_entity_fields(&mut self.fields, &self.schema, entity, reader, "delta")
        {
            if entity.state.updated_paths().is_none() {
                self.fields
                    .commit_paths_from_reader(&mut BitReader::new(baseline), &mut entity.state);
            }
            return Err(err);
        }
        Ok(displaced)
    }

    /// Look up a materialized slot, including an entity that has left the active set.
    #[must_use]
    pub fn find(&self, index: u32) -> Option<&Entity> {
        self.slots.get(index as usize)?.as_deref()
    }

    /// Look up a slot only when its current serial matches the supplied handle.
    #[must_use]
    pub fn find_by_handle(&self, handle: u32) -> Option<&Entity> {
        self.find(handle & SLOT_MASK)
            .filter(|entity| entity.serial == handle >> INDEX_BITS)
    }

    /// The first active entity of a network class in slot order.
    #[must_use]
    pub fn find_by_class_name(&self, name: &str) -> Option<&Entity> {
        self.entities()
            .find(|entity| entity.active && &*entity.class_name == name)
    }

    /// All materialized entities in slot order, including inactive entities.
    pub fn entities(&self) -> impl Iterator<Item = &Entity> {
        self.slots.iter().filter_map(Option::as_deref)
    }
}

fn read_entity_baseline_fields(
    fields: &mut FieldReader,
    schema: &SendTableSchema,
    entity: &mut Entity,
    reader: &mut BitReader<'_>,
) -> Result<(), EntityError> {
    if let Some(serializer) = entity.serializer {
        fields
            .read_baseline_fields(reader, schema, serializer, &mut entity.state)
            .map_err(|source| EntityError::Fields {
                index: entity.index,
                name: entity.class_name.clone(),
                phase: "baseline",
                source,
            })?;
    }
    Ok(())
}

fn read_entity_fields(
    fields: &mut FieldReader,
    schema: &SendTableSchema,
    entity: &mut Entity,
    reader: &mut BitReader<'_>,
    phase: &'static str,
) -> Result<(), EntityError> {
    if let Some(serializer) = entity.serializer {
        fields
            .read_fields(reader, schema, serializer, &mut entity.state)
            .map_err(|source| EntityError::Fields {
                index: entity.index,
                name: entity.class_name.clone(),
                phase,
                source,
            })?;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
enum Command {
    Update,
    Leave,
    Create { class_id: i32, serial: u32 },
    Delete,
}

impl Command {
    #[inline]
    fn read(reader: &mut BitReader<'_>, width: u32) -> Result<(u32, Self), BinaryError> {
        let (offset, cmd) = reader.read_entity_header()?;
        let command = match cmd {
            0 => Self::Update,
            1 => Self::Leave,
            2 => {
                let class_id = reader.read_bits_known(width)? as i32;
                let serial = reader.read_bits_known(17)?;
                reader.read_varuint32()?; // Spawn-group handle.
                Self::Create { class_id, serial }
            }
            _ => Self::Delete,
        };
        Ok((offset, command))
    }
}

/// Extract the build from the first `/dota_v<digits>/` component, or return zero.
#[must_use]
pub fn game_build_from_game_dir(game_dir: &str) -> i32 {
    game_dir
        .match_indices("/dota_v")
        .find_map(|(start, prefix)| {
            let (digits, _) = game_dir[start + prefix.len()..].split_once('/')?;
            (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
                .then(|| digits.parse().unwrap_or(0))
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests;
