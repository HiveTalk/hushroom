//! Cordn outer sealing (`SealedPayload`), unsigned application envelope (`Envelope`),
//! `cordn-em-v1` encrypted media (`MediaCipher`), `imeta`/`emoji-media`, and `cordn-web-backup` v1.

pub mod backup;
pub mod envelope;
pub mod imeta;
pub mod media;
pub mod nip30;
pub mod sealed;

pub use backup::{
    BackupAccount, BackupCodec, BackupCoordinator, BackupDocument, BackupEnvelope, BackupError,
    BackupGroup, BackupLock, BackupManifest, BackupMessage, MultiDeviceBackup, StaircaseExtension,
    StaircaseGroupExtension,
};
pub use envelope::{Envelope, EnvelopeError};
pub use imeta::{EmojiMedia, EmojiReference, Imeta, MediaReference, carries_encrypted_media};
pub use media::{EncryptedMedia, MediaCipherError, blob_address, decrypt, decrypt_ref, encrypt};
pub use nip30::{
    BuiltInPack, EmojiPack, Nip30, PackEmoji, UserGif, fetch_user_expressions, sanitize_shortcode,
};
pub use sealed::{SealedPayload, UnsealError, UnsealedPayload};
