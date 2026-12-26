//! The flash driver, the partition table and the `nvs` records (see `records.rs`). The store opens
//! before the radios, since the Bluetooth needs the pairing that it keeps.

use board_model::{badge::memory::Memory, credentials::Credentials};
use embassy_embedded_hal::adapter::BlockingAsync;
use esp_bootloader_esp_idf::{
    ota_updater::OtaUpdater,
    partitions::{
        self, AppPartitionSubType, DataPartitionSubType, FlashRegion, FlashStorage,
        PARTITION_TABLE_MAX_LEN, PartitionEntry, PartitionType, read_partition_table,
    },
};
use esp_hal::{
    flash::{Config, Flash},
    peripherals::FLASH,
};
use log::error;
use static_cell::{ConstStaticCell, StaticCell};

use crate::records::{self, Buffer, Map};

type Region<'a> = BlockingAsync<FlashRegion<'a, 'static>>;

static FLASH_DRIVER: StaticCell<FlashStorage<'static>> = StaticCell::new();
static TABLE: ConstStaticCell<[u8; PARTITION_TABLE_MAX_LEN]> =
    ConstStaticCell::new([0; PARTITION_TABLE_MAX_LEN]);
static BUFFER: ConstStaticCell<Buffer> = ConstStaticCell::new(Buffer::new());

/// Owns the flash driver and the partition table buffer, so that the OTA updater can be built on
/// them too. It keeps a copy of the `nvs` entry and builds the map on it for each call, which lets
/// the driver be borrowed by the map only while the call runs.
pub struct Store {
    driver: &'static mut FlashStorage<'static>,
    table: &'static mut [u8; PARTITION_TABLE_MAX_LEN],
    nvs: PartitionEntry,
    buffer: &'static mut Buffer,
}

impl Store {
    /// Finds the `nvs` partition and checks that the map opens on it. Returns `None` when the flash
    /// driver, the partition table or the `nvs` partition is unavailable.
    pub fn new(flash: FLASH<'static>) -> Option<Store> {
        let driver = match Flash::new(flash, Config::default()) {
            Ok(driver) => driver,
            Err(err) => {
                error!("Store: flash driver unavailable: {err:?}");
                return None;
            }
        };
        let Some(driver) = FLASH_DRIVER.try_init(driver) else {
            error!("Store: flash driver already taken");
            return None;
        };
        let (Some(table), Some(buffer)) = (TABLE.try_take(), BUFFER.try_take()) else {
            error!("Store: buffers already taken");
            return None;
        };
        let nvs = find_nvs(driver, table)?;
        // Opening the map here reports a bad `nvs` layout at boot rather than on the first call.
        open(driver, nvs)?;
        Some(Store {
            driver,
            table,
            nvs,
            buffer,
        })
    }

    /// The saved Wi-Fi network, or `None` when nothing usable is stored.
    pub async fn load(&mut self) -> Option<Credentials> {
        let mut map = open(self.driver, self.nvs)?;
        records::load_wifi(&mut map, self.buffer).await
    }

    /// Replaces the saved Wi-Fi network. Returns `false` when the flash write failed.
    pub async fn save(&mut self, credentials: &Credentials) -> bool {
        let Some(mut map) = open(self.driver, self.nvs) else {
            return false;
        };
        records::save_wifi(&mut map, self.buffer, credentials).await
    }

    /// Removes the saved Wi-Fi network. Returns `false` when the flash write failed.
    pub async fn forget(&mut self) -> bool {
        let Some(mut map) = open(self.driver, self.nvs) else {
            return false;
        };
        records::forget_wifi(&mut map, self.buffer).await
    }

    /// What the badge keeps of its phone. The defaults when nothing usable is stored.
    pub async fn load_memory(&mut self) -> Memory {
        match open(self.driver, self.nvs) {
            Some(mut map) => records::load_memory(&mut map, self.buffer).await,
            None => Memory::default(),
        }
    }

    /// Replaces what the badge keeps. Returns `false` when the flash write failed.
    pub async fn save_memory(&mut self, memory: &Memory) -> bool {
        let Some(mut map) = open(self.driver, self.nvs) else {
            return false;
        };
        records::save_memory(&mut map, self.buffer, memory).await
    }

    /// Erases everything about the phone, physically. See `records::erase_phone`.
    pub async fn erase_phone(&mut self) -> bool {
        let Some(mut map) = open(self.driver, self.nvs) else {
            return false;
        };
        records::erase_phone(&mut map, self.buffer).await
    }

    /// Hands the flash driver and the partition table buffer to the OTA updater.
    pub fn updater(&mut self) -> Result<OtaUpdater<'_, 'static>, partitions::Error> {
        OtaUpdater::new(self.driver, self.table)
    }

    /// Subtype of the application partition that runs, or `None` when the flash map does not
    /// list the running image.
    pub fn booted_slot(&mut self) -> Result<Option<AppPartitionSubType>, partitions::Error> {
        let table = read_partition_table(self.driver, self.table)?;
        let Some(entry) = table.booted_partition()? else {
            return Ok(None);
        };
        match entry.partition_type() {
            PartitionType::App(subtype) => Ok(Some(subtype)),
            _ => Ok(None),
        }
    }

    /// Reads the first bytes of the application partition `slot`, which need not be the running
    /// one. The OTA updater cannot read a partition by itself, so the store does it.
    pub fn read_app_head(
        &mut self,
        slot: AppPartitionSubType,
        buf: &mut [u8],
    ) -> Result<(), partitions::Error> {
        let table = read_partition_table(self.driver, self.table)?;
        let entry = table
            .find_partition(PartitionType::App(slot))?
            .ok_or(partitions::Error::Invalid)?;
        entry.as_flash_region(self.driver)?.read(0, buf)
    }
}

/// Builds the map on the `nvs` region of the flash. The map borrows the driver, so every call to
/// the store builds its own. Returns `None` when the region or the map layout is rejected.
fn open<'a>(driver: &'a mut FlashStorage<'static>, nvs: PartitionEntry) -> Option<Map<Region<'a>>> {
    match nvs.as_flash_region(driver) {
        Ok(region) => records::open(BlockingAsync::new(region)),
        Err(err) => {
            error!("Store: nvs partition unusable: {err:?}");
            None
        }
    }
}

/// Finds the `nvs` partition. Gives `None` when the table is unreadable or has no such partition.
fn find_nvs(
    driver: &mut FlashStorage<'static>,
    table: &mut [u8; PARTITION_TABLE_MAX_LEN],
) -> Option<PartitionEntry> {
    let found = read_partition_table(driver, table).and_then(|partitions| {
        partitions.find_partition(PartitionType::Data(DataPartitionSubType::Nvs))
    });
    match found {
        Ok(Some(entry)) => Some(entry),
        Ok(None) => {
            error!("Store: nvs partition not found");
            None
        }
        Err(err) => {
            error!("Store: partition table unreadable: {err:?}");
            None
        }
    }
}
