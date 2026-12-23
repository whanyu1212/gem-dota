//! Source 2 incremental tables. Entry history and merge rules follow Clarity's
//! `S2StringTableEmitter`; create/update framing follows Manta's `string_table.go`.

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::Arc;

use crate::binary::{BinaryError, BitReader, stream::MAX_OUTER_FRAME_BYTES};
use crate::proto::{CsvcMsgCreateStringTable, CsvcMsgUpdateStringTable};

/// Errors applying a string-table message.
#[derive(Debug)]
#[non_exhaustive]
pub enum TableError {
    /// An update preceded creation of its table.
    Unknown(i32),
    /// An old replay uses the unsupported LZSS encoding.
    Lzss,
    /// Snappy data is invalid or too large to decode.
    Compressed(String),
    /// A table ended inside an entry.
    Truncated {
        table: String,
        decoded: usize,
        expected: i32,
        source: BinaryError,
    },
}

impl fmt::Display for TableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(id) => write!(f, "string table {id} not found"),
            Self::Lzss => write!(f, "LZSS decompression not supported (old replay)"),
            Self::Compressed(message) => f.write_str(message),
            Self::Truncated {
                table,
                decoded,
                expected,
                ..
            } => write!(
                f,
                "string table {table:?}: data ended after {decoded} of {expected} entries"
            ),
        }
    }
}

impl std::error::Error for TableError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Truncated { source, .. } => Some(source),
            _ => None,
        }
    }
}

fn decompress(data: &[u8], context: impl FnOnce() -> String) -> Result<Vec<u8>, TableError> {
    // An inner Snappy header is untrusted too. Apply the same allocation limit
    // as the outer frame decoder before the decoder allocates its output.
    match snap::raw::decompress_len(data) {
        Ok(len) if len <= MAX_OUTER_FRAME_BYTES => snap::raw::Decoder::new()
            .decompress_vec(data)
            .map_err(|_| TableError::Compressed(context())),
        _ => Err(TableError::Compressed(context())),
    }
}

/// One materialized entry in insertion order.
#[derive(Debug, PartialEq, Eq)]
pub struct TableEntry {
    pub index: i64,
    pub key: Arc<str>,
    pub value: Vec<u8>,
}

/// A named table and its current entries.
#[derive(Debug)]
pub struct StringTable {
    index: usize,
    name: String,
    entries: Vec<TableEntry>,
    positions: HashMap<i64, usize>,
    fixed_bits: Option<usize>,
    compression_flag: bool,
    varint_sizes: bool,
}

impl StringTable {
    /// The table's sequential creation index.
    pub fn index(&self) -> usize {
        self.index
    }

    /// The name sent by the server.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// All entries in original insertion order, including entries updated since creation.
    pub fn entries(&self) -> &[TableEntry] {
        &self.entries
    }

    /// Looks up an entry by its wire index, including sparse indices.
    pub fn get(&self, index: i64) -> Option<&TableEntry> {
        self.positions.get(&index).map(|&pos| &self.entries[pos])
    }

    fn apply(
        &mut self,
        buf: &[u8],
        count: i32,
        notify: impl FnOnce(&Self, &[TableEntry]),
    ) -> Result<(), TableError> {
        if buf.is_empty() {
            return Ok(());
        }
        let mut reader = BitReader::new(buf);
        let mut history: VecDeque<Arc<str>> = VecDeque::with_capacity(32);
        let mut index = -1;
        let mut changes = Vec::new();
        // Decode into a temporary batch so malformed updates leave the table intact.
        for _ in 0..count {
            let read_error = |source| TableError::Truncated {
                table: self.name.clone(),
                decoded: changes.len(),
                expected: count,
                source,
            };
            index += if reader.read_boolean().map_err(read_error)? {
                1
            } else {
                i64::from(reader.read_varuint32().map_err(read_error)?) + 2
            };
            let key = read_key(&mut reader, &history).map_err(read_error)?;
            let key: Arc<str> = self
                .get(index)
                .map_or_else(|| Arc::from(key), |old| Arc::clone(&old.key));
            if history.len() == 32 {
                history.pop_front();
            }
            history.push_back(Arc::clone(&key));
            let (compressed, data) = self.read_value(&mut reader).map_err(read_error)?;
            let value = if compressed {
                decompress(&data, || {
                    format!(
                        "string table {:?}: cannot decompress entry {index}",
                        self.name
                    )
                })?
            } else {
                data
            };
            changes.push(TableEntry { index, key, value });
        }
        notify(self, &changes);
        for item in changes {
            let pos = *self
                .positions
                .entry(item.index)
                .or_insert(self.entries.len());
            if pos == self.entries.len() {
                self.entries.push(item);
            } else {
                self.entries[pos].value = item.value;
            }
        }
        Ok(())
    }

    fn read_value(&self, r: &mut BitReader<'_>) -> Result<(bool, Vec<u8>), BinaryError> {
        if !r.read_boolean()? {
            return Ok((false, vec![]));
        }
        if let Some(bits) = self.fixed_bits {
            return Ok((false, r.read_bits_as_bytes(bits)?));
        }
        let compressed = self.compression_flag && r.read_boolean()?;
        let bytes = if self.varint_sizes {
            r.read_ubit_var()?
        } else {
            r.read_bits(17)?
        };
        Ok((compressed, r.read_bytes(bytes as usize)?))
    }
}

fn read_key(r: &mut BitReader<'_>, history: &VecDeque<Arc<str>>) -> Result<String, BinaryError> {
    if !r.read_boolean()? {
        return Ok(String::new());
    }
    if !r.read_boolean()? {
        return r.read_string();
    }
    let pos = r.read_bits(5)? as usize;
    let size = r.read_bits(5)? as usize;
    let mut prefix = history
        .get(pos)
        .map(|s| s.chars().take(size).collect::<String>())
        .unwrap_or_default();
    prefix.push_str(&r.read_string()?);
    Ok(prefix)
}

/// Replay-owned table registry. Clearing the registry restarts table numbering.
#[derive(Debug, Default)]
pub struct StringTables {
    epoch: u64,
    tables: Vec<StringTable>,
    ids: HashMap<String, usize>,
}

impl StringTables {
    /// Drops all tables when svc_ClearAllStringTables arrives.
    pub fn clear(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.tables.clear();
        self.ids.clear();
    }

    /// Identifies the current registry when table numbers are reused after a clear.
    pub(crate) fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Looks up a table by its creation index.
    pub fn by_id(&self, index: usize) -> Option<&StringTable> {
        self.tables.get(index)
    }

    /// Looks up the most recently created table of this name.
    pub fn by_name(&self, name: &str) -> Option<&StringTable> {
        self.ids.get(name).and_then(|&id| self.by_id(id))
    }

    /// Decodes and registers a create message, assigning its next index only on success.
    ///
    /// # Errors
    /// Returns a decode error for truncated, unsupported or corrupt data.
    pub fn create(&mut self, msg: &CsvcMsgCreateStringTable) -> Result<&StringTable, TableError> {
        let buf = if msg.data_compressed() {
            if msg.string_data().starts_with(b"LZSS") {
                return Err(TableError::Lzss);
            }
            Cow::Owned(decompress(msg.string_data(), || {
                format!("string table {:?}: corrupt compressed data", msg.name())
            })?)
        } else {
            Cow::Borrowed(msg.string_data())
        };
        let mut table = StringTable {
            index: self.tables.len(),
            name: msg.name().to_owned(),
            positions: HashMap::new(),
            entries: Vec::new(),
            fixed_bits: msg
                .user_data_fixed_size()
                .then_some(msg.user_data_size_bits().max(0) as usize),
            compression_flag: msg.flags() & 1 != 0,
            varint_sizes: msg.using_varint_bitcounts(),
        };
        table.apply(&buf, msg.num_entries(), |_, _| {})?;
        self.ids.insert(table.name.clone(), table.index);
        let index = table.index;
        self.tables.push(table);
        Ok(&self.tables[index])
    }

    /// Applies a batch of entry updates to an existing table.
    ///
    /// # Errors
    /// Returns an error for unknown table IDs or undecodable entries.
    pub fn update(&mut self, msg: &CsvcMsgUpdateStringTable) -> Result<&StringTable, TableError> {
        self.update_with(msg, |_, _| {})
    }

    pub(crate) fn update_with(
        &mut self,
        msg: &CsvcMsgUpdateStringTable,
        notify: impl FnOnce(&StringTable, &[TableEntry]),
    ) -> Result<&StringTable, TableError> {
        let table = self
            .tables
            .get_mut(msg.table_id() as usize)
            .ok_or(TableError::Unknown(msg.table_id()))?;
        table.apply(msg.string_data(), msg.num_changed_entries(), notify)?;
        Ok(table)
    }
}
