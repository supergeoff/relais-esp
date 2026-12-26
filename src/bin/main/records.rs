//! The records of the `nvs` partition, through sequential-storage: the Wi-Fi network and what the
//! badge keeps of its phone. They are generic over the flash, so that `host-tests/records` runs
//! them on a mock that cuts the power.
//!
//! A missing or unreadable record reads as absent. A partition that holds another layout is erased,
//! so that a later save can write. Errors are logged by kind only, so no record reaches the log.

use board_model::badge::memory::{MAX_BYTES, Memory, Notes};
use board_model::credentials::{Credentials, RECORD_BYTES};
use embedded_storage_async::nor_flash::MultiwriteNorFlash;
use log::{error, warn};
use sequential_storage::{
    Error,
    cache::{Cache, Uncached},
    map::{MapConfig, MapStorage},
};

/// Key of the Wi-Fi record. The demo used it, with the same encoding.
const WIFI: u8 = 1;
/// Key of what the badge keeps. The key 2 held the volume of the demo, and is ignored.
const MEMORY: u8 = 3;
/// One key byte and the largest record, rounded up to a 4-byte word.
const BUFFER_BYTES: usize = (MAX_BYTES + 1).next_multiple_of(4);
const _: () = assert!(RECORD_BYTES < BUFFER_BYTES);

/// The data buffer of sequential-storage, aligned as the flash wants it.
#[repr(align(4))]
pub struct Buffer([u8; BUFFER_BYTES]);

impl Buffer {
    // The lint measures the value returned, which goes straight into a static.
    #[allow(clippy::large_stack_frames)]
    pub const fn new() -> Buffer {
        Buffer([0; BUFFER_BYTES])
    }

    pub fn bytes(&mut self) -> &mut [u8] {
        &mut self.0
    }
}

pub type Map<F> = MapStorage<u8, F, Cache<Uncached, Uncached, Uncached, u8>>;

/// The map over the whole of `flash`. Gives `None` when its layout is rejected.
pub fn open<F: MultiwriteNorFlash>(flash: F) -> Option<Map<F>> {
    let size = u32::try_from(flash.capacity()).ok()?;
    match MapConfig::<F>::try_new(0..size) {
        Ok(config) => Some(MapStorage::new(flash, config, Cache::new_uncached())),
        Err(err) => {
            error!("Store: nvs partition layout rejected: {err:?}");
            None
        }
    }
}

/// The saved Wi-Fi network, or `None` when nothing usable is stored.
pub async fn load_wifi<F: MultiwriteNorFlash>(
    map: &mut Map<F>,
    buffer: &mut Buffer,
) -> Option<Credentials> {
    fetch(map, buffer, "load", WIFI, Credentials::decode).await
}

/// Replaces the saved Wi-Fi network. Returns `false` when the flash write failed.
pub async fn save_wifi<F: MultiwriteNorFlash>(
    map: &mut Map<F>,
    buffer: &mut Buffer,
    credentials: &Credentials,
) -> bool {
    let mut record = [0; RECORD_BYTES];
    let len = credentials.encode(&mut record);
    put(map, buffer, "save", WIFI, &record[..len]).await
}

/// Removes the saved Wi-Fi network. Returns `false` when the flash write failed.
pub async fn forget_wifi<F: MultiwriteNorFlash>(map: &mut Map<F>, buffer: &mut Buffer) -> bool {
    remove(map, buffer, "forget", WIFI).await
}

/// What the badge keeps of its phone. The defaults when nothing usable is stored.
pub async fn load_memory<F: MultiwriteNorFlash>(map: &mut Map<F>, buffer: &mut Buffer) -> Memory {
    fetch(map, buffer, "load memory", MEMORY, Memory::decode)
        .await
        .unwrap_or_default()
}

/// Replaces what the badge keeps. Returns `false` when the flash write failed. A power cut leaves
/// the former record or the new one.
pub async fn save_memory<F: MultiwriteNorFlash>(
    map: &mut Map<F>,
    buffer: &mut Buffer,
    memory: &Memory,
) -> bool {
    put(map, buffer, "save memory", MEMORY, &memory.encode()).await
}

/// Forgets the phone: erases the partition, so that neither the pairing nor the titles stay in the
/// flash, then writes back the Wi-Fi network and the beep setting. A power cut leaves the former
/// phone or none, and may lose the Wi-Fi network.
// The lint measures the Wi-Fi record and the memory, kept across the erase.
#[allow(clippy::large_stack_frames)]
pub async fn erase_phone<F: MultiwriteNorFlash>(map: &mut Map<F>, buffer: &mut Buffer) -> bool {
    let wifi = load_wifi(map, buffer).await;
    let beep = load_memory(map, buffer).await.notes.beep;
    // Removed first: it takes the oldest copies before the newest, so a cut never brings an older
    // one back. An erase alone could keep a page of old records after the page of the newest.
    remove(map, buffer, "remove memory", MEMORY).await;
    remove(map, buffer, "remove", WIFI).await;
    if let Err(err) = map.erase_all().await {
        log_error("erase", &err);
        return false;
    }
    let wifi_saved = match &wifi {
        Some(credentials) => save_wifi(map, buffer, credentials).await,
        None => true,
    };
    let memory = Memory {
        bond: None,
        notes: Notes {
            beep,
            ..Notes::default()
        },
    };
    save_memory(map, buffer, &memory).await && wifi_saved
}

/// Reads the record under `key` and gives what `decode` makes of it.
async fn fetch<F: MultiwriteNorFlash, T>(
    map: &mut Map<F>,
    buffer: &mut Buffer,
    operation: &str,
    key: u8,
    decode: impl FnOnce(&[u8]) -> Option<T>,
) -> Option<T> {
    match map.fetch_item(buffer.bytes(), &key).await {
        Ok(Some(record)) => {
            let decoded = decode(record);
            if decoded.is_none() {
                warn!("Store: {operation}: unreadable record, treated as absent");
            }
            decoded
        }
        Ok(None) => None,
        Err(err) => {
            log_error(operation, &err);
            if is_foreign(&err) {
                reclaim(map).await;
            }
            None
        }
    }
}

/// Stores `item` under `key`. A partition that holds another layout is erased first, and the write
/// is tried once more. Returns `false` when the write failed.
async fn put<F: MultiwriteNorFlash>(
    map: &mut Map<F>,
    buffer: &mut Buffer,
    operation: &str,
    key: u8,
    item: &[u8],
) -> bool {
    let item = &item;
    let result = match map.store_item(buffer.bytes(), &key, item).await {
        Err(err) if is_foreign(&err) => {
            log_error(operation, &err);
            if !reclaim(map).await {
                return false;
            }
            map.store_item(buffer.bytes(), &key, item).await
        }
        result => result,
    };
    result.inspect_err(|err| log_error(operation, err)).is_ok()
}

async fn remove<F: MultiwriteNorFlash>(
    map: &mut Map<F>,
    buffer: &mut Buffer,
    operation: &str,
    key: u8,
) -> bool {
    map.remove_item(buffer.bytes(), &key)
        .await
        .inspect_err(|err| log_error(operation, err))
        .is_ok()
}

/// Erases the whole partition. Returns `true` when the erase succeeded.
async fn reclaim<F: MultiwriteNorFlash>(map: &mut Map<F>) -> bool {
    match map.erase_all().await {
        Ok(()) => {
            warn!("Store: nvs partition erased to clear its unreadable layout");
            true
        }
        Err(err) => {
            log_error("erase", &err);
            false
        }
    }
}

/// True for the errors that mean the partition holds a layout this code does not read. Any other
/// error, such as a flash failure, leaves the partition alone so that a good record survives.
fn is_foreign<S>(err: &Error<S>) -> bool {
    matches!(err, Error::Corrupted { .. } | Error::LogicBug { .. })
}

fn log_error<S>(operation: &str, err: &Error<S>) {
    let kind = match err {
        Error::Storage { .. } => "flash error",
        Error::FullStorage => "storage full",
        Error::Corrupted { .. } => "corrupted data",
        Error::LogicBug { .. } => "internal error",
        Error::BufferTooBig | Error::BufferTooSmall(_) => "buffer size",
        Error::SerializationError(_) => "serialization error",
        Error::ItemTooBig => "item too big",
        _ => "unknown error",
    };
    error!("Store: {operation} failed: {kind}");
}
