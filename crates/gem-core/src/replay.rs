//! Linear replay dispatch and the reconstructed state at the last readable tick.

mod clock_fields;
mod match_identity;
mod user_messages;
mod wire;

use std::error::Error;
use std::fmt;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use prost::Message;

use crate::binary::{
    BinaryError, DemoReader, DemoStream, InnerMessage, packet::InnerMessageBuffer,
    stream::StreamReadError,
};
use crate::proto::{
    CDemoClassInfo, CDemoFileInfo, CMsgSource1LegacyGameEvent, CsvcMsgServerInfo, EBaseGameEvents,
    EDemoCommands, NetMessages, QuantizedFloatEncoderAliasT, SvcMessages,
};
use crate::schema::{SendTableError, SendTableSchema, SerializerId, parse_send_tables};
use crate::state::{
    entities::{Entity, EntityError, EntityManager, EntityOp, game_build_from_game_dir},
    game_clock::{ClockError, GameClockTracker, GameRules},
    game_events::{GameEvent, GameEvents},
    string_table::{StringTable, StringTables, TableEntry, TableError},
};

use self::clock_fields::{GAME_RULES_CLASS, GameRulesFields};
use self::user_messages::{COMBAT_LOG, SAY_TEXT};

pub use match_identity::MatchIdentity;
pub use user_messages::{ChatEvent, ChatMessage, NeutralItemFound, ReplayMessage, ReplayMessages};

const NET_TICK: u32 = NetMessages::NetTick as u32;
const SERVER_INFO: u32 = SvcMessages::SvcServerInfo as u32;
const CLEAR_TABLES: u32 = SvcMessages::SvcClearAllStringTables as u32;
const CREATE_TABLE: u32 = SvcMessages::SvcCreateStringTable as u32;
const UPDATE_TABLE: u32 = SvcMessages::SvcUpdateStringTable as u32;
const PACKET_ENTITIES: u32 = SvcMessages::SvcPacketEntities as u32;
const GAME_EVENT_LIST: u32 = EBaseGameEvents::GeSource1LegacyGameEventList as u32;
const GAME_EVENT: u32 = EBaseGameEvents::GeSource1LegacyGameEvent as u32;
const INSTANCE_BASELINE: &str = "instancebaseline";

/// A failure reading or applying replay data.
#[derive(Debug)]
#[non_exhaustive]
pub enum ReplayError {
    Binary(BinaryError),
    SendTables(SendTableError),
    StringTable(TableError),
    Entities(EntityError),
    Clock(ClockError),
    Protobuf {
        layer: &'static str,
        type_id: u32,
        source: prost::DecodeError,
    },
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Binary(error) => error.fmt(f),
            Self::SendTables(error) => error.fmt(f),
            Self::StringTable(error) => error.fmt(f),
            Self::Entities(error) => error.fmt(f),
            Self::Clock(error) => error.fmt(f),
            Self::Protobuf {
                layer,
                type_id,
                source,
            } => write!(f, "invalid {layer} message {type_id}: {source}"),
        }
    }
}

impl Error for ReplayError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(match self {
            Self::Binary(error) => error,
            Self::SendTables(error) => error,
            Self::StringTable(error) => error,
            Self::Entities(error) => error,
            Self::Clock(error) => error,
            Self::Protobuf { source, .. } => source,
        })
    }
}

impl From<EntityError> for ReplayError {
    fn from(error: EntityError) -> Self {
        Self::Entities(error)
    }
}

/// The live entity table, names, and clocks at one replay callback.
#[derive(Clone, Copy)]
pub struct EntityReplayState<'a> {
    pub tick: u32,
    pub clock: &'a GameClockTracker,
    pub manager: &'a EntityManager,
    pub string_tables: &'a StringTables,
}

/// Callbacks run synchronously in dispatch order and borrow live replay state.
pub trait ReplayObserver {
    /// Runs after advancing to this outer frame's tick, before applying the frame.
    fn on_outer_message(&mut self, _tick: u32, _type_id: u32) {}

    /// Runs whenever a new send-table schema is installed.
    fn on_schema(&mut self, _schema: &SendTableSchema) {}

    /// Runs after applying this entity operation and before reading the next one.
    fn on_entity(
        &mut self,
        _tick: u32,
        _schema: &SendTableSchema,
        _entity: &Entity,
        _op: EntityOp,
    ) {
    }

    /// Runs after one entity operation, with access to the table at that point
    /// in the packet. A deleted entity is passed separately from the table.
    fn on_entity_with_state(
        &mut self,
        tick: u32,
        _clock: &GameClockTracker,
        manager: &EntityManager,
        entity: &Entity,
        op: EntityOp,
    ) {
        self.on_entity(tick, manager.schema(), entity, op);
    }

    /// Runs after one entity operation, with access to the current string tables.
    /// A create can displace the previous slot occupant without a delete callback.
    fn on_entity_in_replay(
        &mut self,
        state: EntityReplayState<'_>,
        entity: &Entity,
        op: EntityOp,
        _displaced: Option<Box<Entity>>,
    ) {
        self.on_entity_with_state(state.tick, state.clock, state.manager, entity, op);
    }

    /// Runs after a network tick refreshes the clock, before the packet's entity deltas.
    fn on_tick_start(&mut self, _replay: &Replay, _net_tick: u32) {}

    /// Runs for a legacy event with a registered descriptor.
    fn on_game_event(&mut self, _replay: &Replay, _event: GameEvent<'_>) {}

    /// Runs for each decoded combat log entry in replay dispatch order.
    fn on_combat_log(&mut self, _entry: &crate::state::combat_log::CombatLogEntry) {}

    /// Runs for a decoded chat event after any combat log entry it produces.
    fn on_chat_event(&mut self, _event: &ChatEvent) {}

    /// Selects inner messages to deliver to this observer. The selection must
    /// remain stable during a packet.
    fn wants_inner_message(&self, _type_id: u32) -> bool {
        false
    }

    /// Dispatch a selected payload without an allocation for borrowed decoders.
    /// The default preserves the owned message callback.
    ///
    /// # Errors
    /// Decoding errors stop dispatch at the offending message.
    fn on_inner_payload(
        &mut self,
        replay: &Replay,
        type_id: u32,
        data: &[u8],
    ) -> Result<(), ReplayError> {
        self.on_inner_message(
            replay,
            &InnerMessage {
                type_id,
                data: data.to_vec(),
            },
        );
        Ok(())
    }

    /// Runs after core processing of a selected inner message.
    fn on_inner_message(&mut self, _replay: &Replay, _message: &InnerMessage) {}

    /// Live incremental changes in wire order, after successful decoding and
    /// before merging into the table. Excludes sign-on and snapshot contents.
    fn on_string_table_update(
        &mut self,
        _epoch: u64,
        _table: &StringTable,
        _changes: &[TableEntry],
    ) {
    }

    /// Runs after all messages in a packet have been applied.
    fn on_packet_end(&mut self, _replay: &Replay) {}

    /// Runs after the completed packet carrying the first post-game marker.
    fn on_game_end(&mut self, _replay: &Replay) {}
}

impl ReplayObserver for () {}

/// The reconstructed replay, including the readable prefix of a damaged stream.
#[derive(Default)]
pub struct Replay {
    pub tick: u32,
    pub clock: GameClockTracker,
    pub entity_manager: Option<EntityManager>,
    pub string_tables: StringTables,
    pub game_events: GameEvents,
    pub file_info: Option<CDemoFileInfo>,
    /// Original file info, including legacy player names that are not UTF-8.
    pub file_info_payload: Option<Vec<u8>>,
    pub match_identity: MatchIdentity,
    pub messages: ReplayMessages,
    pub game_build: i32,
    pub parse_error: Option<ReplayError>,
    pub truncated_at_tick: Option<u32>,
    pending_server_info: Option<CsvcMsgServerInfo>,
    float_aliases: Vec<QuantizedFloatEncoderAliasT>,
    game_rules_serializer: Option<SerializerId>,
    game_rules_index: Option<u32>,
    game_rules_fields: GameRulesFields,
    inner_buffer: InnerMessageBuffer,
}

fn proto_error(layer: &'static str, type_id: u32, source: prost::DecodeError) -> ReplayError {
    ReplayError::Protobuf {
        layer,
        type_id,
        source,
    }
}

fn decode<M: Message + Default>(
    data: &[u8],
    layer: &'static str,
    type_id: u32,
) -> Result<M, ReplayError> {
    M::decode(data).map_err(|source| proto_error(layer, type_id, source))
}

fn priority(type_id: u32) -> i8 {
    match type_id {
        NET_TICK | SERVER_INFO | CLEAR_TABLES | CREATE_TABLE | UPDATE_TABLE => -10,
        PACKET_ENTITIES => 5,
        GAME_EVENT | COMBAT_LOG | SAY_TEXT => 10,
        _ => 0,
    }
}

const CORE_MESSAGE_IDS: [u32; 16] = [
    NET_TICK,
    SERVER_INFO,
    CLEAR_TABLES,
    CREATE_TABLE,
    UPDATE_TABLE,
    PACKET_ENTITIES,
    GAME_EVENT_LIST,
    GAME_EVENT,
    user_messages::SVC_USER_MESSAGE,
    user_messages::COMBAT_LOG,
    user_messages::CHAT_EVENT,
    user_messages::CHAT_MESSAGE,
    user_messages::MATCH_METADATA,
    user_messages::MATCH_DETAILS,
    user_messages::NEUTRAL_ITEM,
    user_messages::SAY_TEXT,
];

const CORE_MESSAGE_MASK: [u64; 10] = {
    let mut mask = [0u64; 10];
    let mut i = 0;
    while i < CORE_MESSAGE_IDS.len() {
        let id = CORE_MESSAGE_IDS[i] as usize;
        mask[id >> 6] |= 1u64 << (id & 63);
        i += 1;
    }
    mask
};

#[inline]
fn is_core_message(type_id: u32) -> bool {
    let idx = (type_id as usize) >> 6;
    idx < CORE_MESSAGE_MASK.len() && (CORE_MESSAGE_MASK[idx] & (1u64 << (type_id & 63))) != 0
}

/// Reconstructs entity state and dispatches messages from a Source 2 demo.
///
/// A data error ends dispatch and is recorded with the last tick reached. Earlier
/// operations remain applied, including earlier entities in the same packet.
/// A rejected demo header is recorded at tick zero.
#[must_use]
pub fn parse_replay(data: &[u8], observer: &mut impl ReplayObserver) -> Replay {
    let mut replay = Replay::default();
    if let Err(error) = replay.run(data, observer) {
        replay.parse_error = Some(error);
        replay.truncated_at_tick = Some(replay.tick);
    }
    replay.clock.finish();
    replay.fill_match_identity();
    replay
}

enum RunFailure {
    Replay(ReplayError),
    Io(std::io::Error),
}

impl From<ReplayError> for RunFailure {
    fn from(error: ReplayError) -> Self {
        Self::Replay(error)
    }
}

impl From<StreamReadError> for RunFailure {
    fn from(error: StreamReadError) -> Self {
        match error {
            StreamReadError::Binary(err) => Self::Replay(ReplayError::Binary(err)),
            StreamReadError::Io(err) => Self::Io(err),
        }
    }
}

/// Streams and reconstructs entity state from a buffered Source 2 demo reader.
#[must_use]
pub fn parse_replay_reader<R: BufRead>(
    reader: R,
    total_len: Option<u64>,
    observer: &mut impl ReplayObserver,
) -> Replay {
    let mut replay = Replay::default();
    if let Err(error) = replay.run_reader_preserving_io(reader, total_len, observer) {
        let replay_err = match error {
            RunFailure::Replay(err) => err,
            RunFailure::Io(err) => ReplayError::Binary(BinaryError::Io(err.to_string())),
        };
        replay.parse_error = Some(replay_err);
        replay.truncated_at_tick = Some(replay.tick);
    }
    replay.clock.finish();
    replay.fill_match_identity();
    replay
}

/// Opens and streams a Source 2 demo file from disk without buffering the whole file.
///
/// # Errors
///
/// Returns an `std::io::Error` if opening or reading the file fails; malformed or truncated
/// replay content is captured in `Replay::parse_error` and `Replay::truncated_at_tick`.
pub fn parse_replay_file(
    path: &Path,
    observer: &mut impl ReplayObserver,
) -> Result<Replay, std::io::Error> {
    let file = File::open(path)?;
    // Non-regular files (FIFOs, named pipes, /dev/fd/N) report length 0; stream to EOF instead.
    let total_len = file
        .metadata()
        .ok()
        .filter(|m| m.is_file())
        .map(|m| m.len());
    let reader = BufReader::with_capacity(64 * 1024, file);
    let mut replay = Replay::default();
    match replay.run_reader_preserving_io(reader, total_len, observer) {
        Ok(()) => {}
        Err(RunFailure::Io(err)) => return Err(err),
        Err(RunFailure::Replay(err)) => {
            replay.parse_error = Some(err);
            replay.truncated_at_tick = Some(replay.tick);
        }
    }
    replay.clock.finish();
    replay.fill_match_identity();
    Ok(replay)
}

impl Replay {
    pub(crate) fn entity_state(&self) -> Option<EntityReplayState<'_>> {
        Some(EntityReplayState {
            tick: self.tick,
            clock: &self.clock,
            manager: self.entity_manager.as_ref()?,
            string_tables: &self.string_tables,
        })
    }

    fn run_frame(
        &mut self,
        tick: u32,
        msg_type: u32,
        data: &[u8],
        previous_tick: &mut Option<u32>,
        observer: &mut impl ReplayObserver,
    ) -> Result<(), ReplayError> {
        self.tick = tick;
        if *previous_tick != Some(tick) {
            *previous_tick = Some(tick);
            let rules = self.game_rules();
            self.clock
                .snapshot_tick_start(rules)
                .map_err(ReplayError::Clock)?;
        }
        observer.on_outer_message(tick, msg_type);
        self.dispatch_outer(msg_type, data, observer)
    }

    fn run(&mut self, data: &[u8], observer: &mut impl ReplayObserver) -> Result<(), ReplayError> {
        let mut stream = DemoStream::new(data).map_err(ReplayError::Binary)?;
        let mut previous_tick = None;
        while let Some(frame) = stream.next_message().map_err(ReplayError::Binary)? {
            self.run_frame(
                frame.tick,
                frame.msg_type,
                &frame.data,
                &mut previous_tick,
                observer,
            )?;
        }
        Ok(())
    }

    fn run_reader_preserving_io<R: BufRead>(
        &mut self,
        reader: R,
        total_len: Option<u64>,
        observer: &mut impl ReplayObserver,
    ) -> Result<(), RunFailure> {
        let mut demo = DemoReader::new_preserving_io(reader, total_len)?;
        let mut previous_tick = None;
        while let Some((tick, msg_type, data)) = demo.next_frame_preserving_io()? {
            self.run_frame(tick, msg_type, data, &mut previous_tick, observer)?;
        }
        Ok(())
    }

    fn dispatch_outer(
        &mut self,
        type_id: u32,
        data: &[u8],
        observer: &mut impl ReplayObserver,
    ) -> Result<(), ReplayError> {
        use EDemoCommands::*;
        match EDemoCommands::try_from(type_id as i32) {
            Ok(DemFileInfo) => {
                let info = match_identity::decode_file_info(data).map_err(|source| {
                    ReplayError::Protobuf {
                        layer: "outer",
                        type_id,
                        source,
                    }
                })?;
                self.match_identity.apply_file_info(&info);
                self.file_info = Some(info);
                self.file_info_payload = Some(data.to_vec());
            }
            Ok(DemSendTables) => {
                self.on_send_tables(data)?;
                if let Some(manager) = &self.entity_manager {
                    observer.on_schema(manager.schema());
                }
            }
            Ok(DemClassInfo) => {
                let msg: CDemoClassInfo = decode(data, "outer", type_id)?;
                if let Some(manager) = &mut self.entity_manager {
                    manager.on_class_info(&msg, &self.string_tables);
                }
            }
            Ok(DemPacket | DemSignonPacket) => {
                let packet_data = wire::decode_demo_packet_data(data)
                    .map_err(|source| proto_error("outer", type_id, source))?;
                self.dispatch_packet(&packet_data, type_id == DemSignonPacket as u32, observer)?;
            }
            Ok(DemFullPacket) => {
                if let Some(packet_data) = wire::decode_full_packet_data(data)
                    .map_err(|source| proto_error("outer", type_id, source))?
                {
                    // Linear replay parsing already has the incremental string tables.
                    self.dispatch_packet(&packet_data, false, observer)?;
                }
            }
            _ => (),
        }
        Ok(())
    }

    fn dispatch_packet(
        &mut self,
        data: &[u8],
        signon: bool,
        observer: &mut impl ReplayObserver,
    ) -> Result<(), ReplayError> {
        let mut buf = std::mem::take(&mut self.inner_buffer);
        let read_res = buf
            .read_filtered(data, |id| {
                is_core_message(id) || observer.wants_inner_message(id)
            })
            .map_err(ReplayError::Binary);
        if let Err(err) = read_res {
            self.inner_buffer = buf;
            return Err(err);
        }
        // Stable sorting preserves wire order within each group. In particular,
        // the baselines must be ready before decoding any entity delta.
        buf.sort_by_priority(priority);
        let game_already_ended = self.messages.post_game_tick.is_some();
        let result: Result<(), ReplayError> = buf.iter(data).try_for_each(|(type_id, payload)| {
            self.dispatch_inner(type_id, payload, signon, observer)?;
            if observer.wants_inner_message(type_id) {
                observer.on_inner_payload(self, type_id, payload)?;
            }
            Ok(())
        });
        self.inner_buffer = buf;
        result?;
        observer.on_packet_end(self);
        if !game_already_ended && self.messages.post_game_tick.is_some() {
            observer.on_game_end(self);
        }
        Ok(())
    }

    fn dispatch_inner(
        &mut self,
        type_id: u32,
        data: &[u8],
        signon: bool,
        observer: &mut impl ReplayObserver,
    ) -> Result<(), ReplayError> {
        match type_id {
            NET_TICK => {
                let tick = wire::decode_net_tick(data)
                    .map_err(|source| proto_error("inner", type_id, source))?;
                self.clock.on_net_tick(tick);
                if let Some(rules) = self.game_rules() {
                    self.clock
                        .update(rules, self.tick)
                        .map_err(ReplayError::Clock)?;
                }
                observer.on_tick_start(self, tick);
            }
            SERVER_INFO => self.on_server_info(decode(data, "inner", type_id)?)?,
            CLEAR_TABLES => self.string_tables.clear(),
            CREATE_TABLE => {
                let table = self
                    .string_tables
                    .create(&decode(data, "inner", type_id)?)
                    .map_err(ReplayError::StringTable)?;
                if table.name() == INSTANCE_BASELINE {
                    self.refresh_baselines();
                }
            }
            UPDATE_TABLE => {
                let epoch = self.string_tables.epoch();
                let table = self
                    .string_tables
                    .update_with(&decode(data, "inner", type_id)?, |table, changes| {
                        if !signon {
                            observer.on_string_table_update(epoch, table, changes);
                        }
                    })
                    .map_err(ReplayError::StringTable)?;
                if table.name() == INSTANCE_BASELINE {
                    self.refresh_baselines();
                }
            }
            PACKET_ENTITIES => self.on_packet_entities(data, observer)?,
            GAME_EVENT_LIST => self.game_events.register(&decode(data, "inner", type_id)?),
            GAME_EVENT => {
                let msg: CMsgSource1LegacyGameEvent = decode(data, "inner", type_id)?;
                if let Some(event) = self.game_events.event(&msg) {
                    observer.on_game_event(self, event);
                    self.messages.on_legacy_event(
                        event,
                        &self.string_tables,
                        self.tick,
                        self.clock.game_time_s,
                        observer,
                    );
                }
            }
            _ => self.dispatch_user_message(type_id, data, observer)?,
        }
        Ok(())
    }

    fn on_send_tables(&mut self, data: &[u8]) -> Result<(), ReplayError> {
        let schema = parse_send_tables(data, self.game_build, &self.float_aliases)
            .map_err(ReplayError::SendTables)?;
        self.game_rules_serializer = schema.serializer_id(GAME_RULES_CLASS);
        let manager = self.entity_manager.insert(EntityManager::new(schema));
        self.game_rules_index = None;
        self.game_rules_fields = GameRulesFields::default();
        if let Some(msg) = self.pending_server_info.take() {
            manager.on_server_info(&msg)?;
            self.game_build = manager.game_build();
        }
        Ok(())
    }

    fn on_server_info(&mut self, mut msg: CsvcMsgServerInfo) -> Result<(), ReplayError> {
        let build = game_build_from_game_dir(msg.game_dir());
        if build != 0 {
            self.game_build = build;
        }
        self.float_aliases = msg
            .game_session_config
            .take()
            .map_or_else(Vec::new, |config| config.quantized_float_encoder_aliases);
        if let Some(manager) = &mut self.entity_manager {
            manager.on_server_info(&msg)?;
            self.game_build = manager.game_build();
        } else {
            // The schema needs the aliases now, and the manager needs ServerInfo later.
            self.pending_server_info = Some(msg);
        }
        Ok(())
    }

    fn refresh_baselines(&mut self) {
        if let Some(manager) = &mut self.entity_manager {
            manager.on_baseline_updated(&self.string_tables);
        }
    }

    fn on_packet_entities(
        &mut self,
        data: &[u8],
        observer: &mut impl ReplayObserver,
    ) -> Result<(), ReplayError> {
        let Some(manager) = self
            .entity_manager
            .as_mut()
            .filter(|manager| manager.class_id_size() > 0)
        else {
            return Ok(());
        };
        let view = wire::decode_packet_entities(data)
            .map_err(|source| proto_error("inner", PACKET_ENTITIES, source))?;
        let game_rules_serializer = self.game_rules_serializer;
        manager.try_on_packet_entities_raw(
            view.updated_entries,
            view.legacy_is_delta,
            &view.entity_data,
            |manager, entity, op, displaced| {
                if op.has(EntityOp::CREATED) && self.game_rules_index == Some(entity.index) {
                    self.game_rules_index = None;
                }
                let is_game_rules = match game_rules_serializer {
                    Some(id) => entity.serializer == Some(id),
                    None => entity.class_name.as_ref() == GAME_RULES_CLASS,
                };
                if is_game_rules {
                    let rules = self.game_rules_fields.read(manager.schema(), entity);
                    self.clock
                        .observe_game_start(rules, self.tick)
                        .map_err(ReplayError::Clock)?;
                }
                observer.on_entity_in_replay(
                    EntityReplayState {
                        tick: self.tick,
                        clock: &self.clock,
                        manager,
                        string_tables: &self.string_tables,
                    },
                    entity,
                    op,
                    displaced,
                );
                Ok(())
            },
        )
    }

    fn game_rules(&mut self) -> Option<GameRules> {
        let manager = self.entity_manager.as_ref()?;
        let entity = self
            .game_rules_index
            .and_then(|index| manager.find(index))
            .filter(|entity| entity.active && entity.class_name.as_ref() == GAME_RULES_CLASS)
            .or_else(|| manager.find_by_class_name(GAME_RULES_CLASS));
        self.game_rules_index = entity.map(|entity| entity.index);
        entity.map(|entity| self.game_rules_fields.read(manager.schema(), entity))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{CDemoSendTables, CsvcMsgFlattenedSerializer, ProtoFlattenedSerializerT};

    #[test]
    fn modifiers_receive_only_live_incremental_table_updates() {
        use crate::binary::test_bits::Bits;
        use crate::proto::{
            CDemoFullPacket, CDemoPacket, CDemoStringTables, CsvcMsgCreateStringTable,
            CsvcMsgUpdateStringTable,
            c_demo_string_tables::{ItemsT, TableT},
        };
        use EDemoCommands::*;

        #[derive(Default)]
        struct Updates(Vec<i64>);
        impl ReplayObserver for Updates {
            fn on_string_table_update(
                &mut self,
                _: u64,
                table: &StringTable,
                changes: &[TableEntry],
            ) {
                assert_eq!(table.name(), "ActiveModifiers");
                self.0.extend(changes.iter().map(|entry| entry.index));
            }
        }

        let mut replay = Replay::default();
        let mut updates = Updates::default();
        let name = Some("ActiveModifiers".to_owned());
        let create = CsvcMsgCreateStringTable {
            name: name.clone(),
            num_entries: Some(1),
            string_data: Some(vec![1]),
            ..Default::default()
        };
        replay
            .dispatch_inner(CREATE_TABLE, &create.encode_to_vec(), false, &mut updates)
            .unwrap();

        let payload = CsvcMsgUpdateStringTable {
            table_id: Some(0),
            num_changed_entries: Some(1),
            string_data: Some(vec![1]),
        }
        .encode_to_vec();
        let mut bits = Bits::default();
        // UBitVar for svc_UpdateStringTable, then a single-byte size.
        bits.put(0x10 | (UPDATE_TABLE & 15), 6);
        bits.put(UPDATE_TABLE >> 4, 4);
        bits.put(payload.len() as u32, 8);
        for byte in payload {
            bits.put(byte.into(), 8);
        }
        let packet = CDemoPacket {
            data: Some(bits.bytes),
        };
        replay
            .dispatch_outer(
                DemSignonPacket as u32,
                &packet.encode_to_vec(),
                &mut updates,
            )
            .unwrap();
        assert!(updates.0.is_empty());
        replay
            .dispatch_outer(DemPacket as u32, &packet.encode_to_vec(), &mut updates)
            .unwrap();
        assert_eq!(updates.0, [0]);
        let full = CDemoFullPacket {
            string_table: Some(CDemoStringTables {
                tables: vec![TableT {
                    table_name: name,
                    items: vec![ItemsT {
                        str: Some("0".into()),
                        data: Some(vec![1]),
                    }],
                    ..Default::default()
                }],
            }),
            packet: Some(packet),
        };
        replay
            .dispatch_outer(DemFullPacket as u32, &full.encode_to_vec(), &mut updates)
            .unwrap();
        assert_eq!(updates.0, [0, 0]);
    }

    #[test]
    fn keeps_schema_on_server_error() {
        let mut replay = Replay::default();
        replay
            .on_server_info(CsvcMsgServerInfo {
                max_classes: Some(0),
                ..Default::default()
            })
            .unwrap();
        let flattened = CsvcMsgFlattenedSerializer {
            symbols: vec!["Test".to_owned()],
            serializers: vec![ProtoFlattenedSerializerT {
                serializer_name_sym: Some(0),
                ..Default::default()
            }],
            ..Default::default()
        };
        let send_tables = CDemoSendTables {
            data: Some(flattened.encode_length_delimited_to_vec()),
        }
        .encode_to_vec();
        let mut demo = b"PBDEMS2\0\0\0\0\0\0\0\0\0".to_vec();
        demo.extend([
            EDemoCommands::DemSendTables as u8,
            12,
            send_tables.len() as u8,
        ]);
        demo.extend(send_tables);

        let error = replay.run(&demo, &mut ()).unwrap_err();
        assert!(matches!(
            error,
            ReplayError::Entities(EntityError::ClassCount(0))
        ));
        assert_eq!(replay.tick, 12);
        let manager = replay.entity_manager.unwrap();
        assert!(manager.schema().serializer_id("Test").is_some());
        assert_eq!(manager.class_id_size(), 0);
    }

    #[test]
    fn parse_replay_file_propagates_directory_io_error() {
        let dir = std::env::temp_dir();
        let result = parse_replay_file(&dir, &mut ());
        assert!(result.is_err());
    }

    #[test]
    fn parse_replay_reader_never_panics_on_mutated_fixture() {
        use std::io::Cursor;
        use std::path::PathBuf;

        use crate::binary::read_replay_file;
        use crate::collectors::EntityCollectors;

        fn xorshift64(state: &mut u64) -> u64 {
            *state ^= *state << 13;
            *state ^= *state >> 7;
            *state ^= *state << 17;
            *state
        }

        fn run_corrupt_case(bytes: &[u8]) {
            let mut collectors = EntityCollectors::new(Vec::new(), 150);
            let replay = parse_replay_reader(
                Cursor::new(bytes),
                Some(bytes.len() as u64),
                &mut collectors,
            );
            let _ = collectors.finish_for_match(&replay);
        }

        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/ti14_finals_g3_xg_vs_falcons_truncated.dem");
        let full = read_replay_file(&fixture).expect("committed fixture readable");
        let sample = &full[..full.len().min(128 * 1024)];

        let mut rng = 0x9E37_79B9_7F4A_7C15_u64;
        for case_idx in 0..24 {
            let mut mutated = sample.to_vec();
            let edits = 1 + (xorshift64(&mut rng) % 8) as usize;
            let min_offset = if case_idx < 2 { 0 } else { 8 };
            let span = (mutated.len() - min_offset).max(1);
            for _ in 0..edits {
                let offset = min_offset + (xorshift64(&mut rng) as usize % span);
                let byte = (xorshift64(&mut rng) & 0xFF) as u8;
                mutated[offset] ^= byte.max(1);
            }
            run_corrupt_case(&mutated);
        }

        for prefix_len in [0, 1, 7, 8, 15, 16, 17, 32, 128, 1024, 16384, 65536] {
            let end = prefix_len.min(sample.len());
            run_corrupt_case(&sample[..end]);
        }

        let mut random_stream = Vec::with_capacity(16 + 4096);
        random_stream.extend_from_slice(b"PBDEMS2\0\0\0\0\0\0\0\0\0");
        for _ in 0..4096 {
            random_stream.push((xorshift64(&mut rng) & 0xFF) as u8);
        }
        run_corrupt_case(&random_stream);
    }

    #[test]
    fn core_message_bitset_matches_explicit_ids() {
        for id in 0..=2000u32 {
            let expected = matches!(
                id,
                NET_TICK
                    | SERVER_INFO
                    | CLEAR_TABLES
                    | CREATE_TABLE
                    | UPDATE_TABLE
                    | PACKET_ENTITIES
                    | GAME_EVENT_LIST
                    | GAME_EVENT
            ) || user_messages::handles(id);
            assert_eq!(is_core_message(id), expected, "mismatch for type_id={id}");
        }
    }
}
