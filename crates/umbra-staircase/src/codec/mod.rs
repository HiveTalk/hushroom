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
pub use imeta::{carries_encrypted_media, EmojiMedia, EmojiReference, Imeta, MediaReference};
pub use media::{blob_address, decrypt, decrypt_ref, encrypt, EncryptedMedia, MediaCipherError};
pub use nip30::{
    fetch_user_expressions, sanitize_shortcode, BuiltInPack, EmojiPack, Nip30, PackEmoji, UserGif,
};
pub use sealed::{SealedPayload, UnsealError, UnsealedPayload};
