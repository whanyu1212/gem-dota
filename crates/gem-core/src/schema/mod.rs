//! Source 2 send-table schemas and field-value decoders.

mod decoder;
mod field_path;
mod field_reader;
mod field_state;
mod model;
mod patches;
mod quantized_float;
mod sendtable;

pub use decoder::{Decoder, FieldValue, FloatParameters};
pub use field_path::{FieldPath, FieldPathError, MAX_FIELD_PATH_DEPTH, read_field_paths};
pub use field_reader::{FieldReadError, FieldReader};
pub use field_state::{FieldSlot, FieldState, FieldStateError};
pub use model::{
    Field, FieldDeclaration, FieldId, FieldShape, FieldType, SendTableSchema, Serializer,
    SerializerId,
};
pub use quantized_float::{QuantizedFloatDecoder, QuantizedFloatError};
pub use sendtable::{SendTableError, parse_send_tables};
