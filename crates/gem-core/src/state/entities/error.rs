use std::fmt;
use std::sync::Arc;

use crate::binary::BinaryError;
use crate::schema::FieldReadError;

/// Failure to decode an entity packet or apply a lifecycle transition.
#[derive(Debug)]
#[non_exhaustive]
pub enum EntityError {
    /// ServerInfo supplied an invalid maximum class count.
    ClassCount(i32),
    /// A command header could not be read.
    Header { entry: i32, source: BinaryError },
    /// The slot exceeds the server-initialized entity pool.
    SlotIndex(u64),
    /// The create header names a class absent from ClassInfo.
    UnknownClass { index: u32, class_id: i32 },
    /// A new entity was installed but has no matching class baseline.
    MissingBaseline {
        index: u32,
        class_id: i32,
        name: Arc<str>,
    },
    /// An update addressed an empty slot.
    MissingUpdate(u32),
    /// A leave or delete addressed an empty slot.
    MissingLeave(u32),
    /// A leave or delete addressed an entity that already left.
    AlreadyInactive { index: u32, name: Arc<str> },
    /// A baseline or delta failed while applying the entity's fields.
    Fields {
        index: u32,
        name: Arc<str>,
        phase: &'static str,
        source: FieldReadError,
    },
}

impl fmt::Display for EntityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ClassCount(count) => write!(f, "invalid maximum class count {count}"),
            Self::Header { entry, source } => write!(f, "entity entry {entry} header: {source}"),
            Self::SlotIndex(index) => {
                write!(f, "entity slot {index} outside the initialized entity pool")
            }
            Self::UnknownClass { index, class_id } => {
                write!(f, "unknown class id {class_id} creating entity {index}")
            }
            Self::MissingBaseline {
                index,
                class_id,
                name,
            } => write!(
                f,
                "unable to find baseline for class id {class_id} ({name}) creating entity {index}"
            ),
            Self::MissingUpdate(index) => write!(f, "update on missing entity {index}"),
            Self::MissingLeave(index) => write!(f, "leave on missing entity {index}"),
            Self::AlreadyInactive { index, name } => write!(
                f,
                "entity {index} ({name}) ordered to leave, already inactive"
            ),
            Self::Fields {
                index,
                name,
                phase,
                source,
            } => write!(f, "entity {index} ({name}) {phase}: {source}"),
        }
    }
}

impl std::error::Error for EntityError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Header { source, .. } => Some(source),
            Self::Fields { source, .. } => Some(source),
            _ => None,
        }
    }
}
