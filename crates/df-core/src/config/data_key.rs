//! The instance configuration section `dataKey` (design D4 of `oauth-grant-storage`).

use serde::{Deserialize, Serialize};

use crate::sealed::{Algorithm, KeyId};

/// Which data key seals new values, and which key IDs may be discarded when unreadable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct DataKeyConfig {
    /// Key ID for new writes.
    pub id: KeyId,
    /// Algorithm of key `id`. A key ID is used with one algorithm only.
    pub algorithm: Algorithm,
    /// Key IDs whose sealed values are discarded at start when their data key is unreadable.
    pub discard_unreadable: Vec<KeyId>,
}

impl Default for DataKeyConfig {
    fn default() -> Self {
        Self {
            id: KeyId::new(1).expect("1 is a key ID"),
            algorithm: Algorithm::XChaCha20Poly1305,
            discard_unreadable: Vec::new(),
        }
    }
}
