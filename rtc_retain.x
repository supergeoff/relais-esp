/* The bootloader keeps the address of the running image in the last 16 bytes of the RTC fast
   memory (rtc_retain_mem_t of ESP-IDF, aligned on 8 bytes, at 0x600FFFF0), for a fast wake from
   the deep sleep. `.rtc_fast.persistent` is the last section of the app in this memory. */
ASSERT(_rtc_fast_persistent_end <= 0x600ffff0,
       "RTC fast data reaches the memory reserved by the bootloader at 0x600ffff0")
