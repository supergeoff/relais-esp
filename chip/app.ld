/* Flash code and constants share one MMU table: .text starts in pages that .rodata does not use.
   IRAM 0x40378000 and DRAM 0x3fc88000 are the same memory. */
MEMORY {
  iram (rwx) : ORIGIN = 0x40378000, LENGTH = 0x40000
  dram (rw)  : ORIGIN = 0x3fc88000, LENGTH = 0x65000
  irom (rx)  : ORIGIN = 0x42000020, LENGTH = 8M - 0x20
  drom (r)   : ORIGIN = 0x3c000020, LENGTH = 8M - 0x20
  rtc (rw)   : ORIGIN = 0x600fe000, LENGTH = 0x2000
}
ENTRY(entry)
INCLUDE esp32s3.rom.ld
INCLUDE esp32s3.rom.bt_funcs.ld
INCLUDE esp32s3.rom.libc.ld
INCLUDE esp32s3.rom.libgcc.ld
SECTIONS {
  /* espflash finds this section by its name and writes the SHA-256 of the ELF in it. */
  .flash.appdesc : { KEEP(*(.rodata_desc)) } > drom
  .rodata : { *(.rodata .rodata* .srodata*) . = ALIGN(4); _rodata_end = .; } > drom
  /* Vectors, context switch, kernel and everything that runs while the flash clock or cache changes. */
  .iram : {
    KEEP(*(.iram.vectors))
    *(.entry.text.literal .entry.text)
    *(.literal.chip_isr .text.chip_isr)
    /* The kernel entries of the board package, into which LLVM inlines the kernel functions they call. */
    *(.literal.*board.chip_start* .text.*board.chip_start* .literal.*board.chip_isr* .text.*board.chip_isr*)
    *(.literal.*board.chip_exit* .text.*board.chip_exit* .literal.*board.chip_timer_task* .text.*board.chip_timer_task*)
    *(.literal.*board.chip_fatal_double* .text.*board.chip_fatal_double*)
    *(.literal.*chip.kernel.* .literal.*chip.ram.* .literal.*chip.sleep.* .iram.text.literal .iram1.literal .literal.iram1.*)
    /* Code the radio libraries need while the flash cache is off. */
    *(.wifi0iram.*literal .wifirxiram.*literal .wifislpiram.*literal .wifislprxiram.*literal .wifiorslpiram.*literal .wifiextrairam.*literal)
    *(.wifi0iram .wifi0iram.* .wifirxiram .wifirxiram.* .wifislpiram .wifislpiram.* .wifislprxiram .wifislprxiram.* .wifiorslpiram .wifiorslpiram.* .wifiextrairam .wifiextrairam.*)
    *(.coexiram .coexiram.* .coexsleepiram .coexsleepiram.* .phyiram .phyiram.* .high_perf_code_iram .isr_iram .conn_iram .sleep_iram)
    *(.iram.text .iram.text.* .iram1 .iram1.* .text.*chip.kernel.* .text.*chip.ram.* .text.*chip.sleep.*)
    . = ALIGN(16);
  } > iram
  .dram_gap (NOLOAD) : { . += SIZEOF(.iram); } > dram
  /* Blood runtime state that the kernel saves for each task. It is outside .bss, which the start clears:
     the word keeps it in the image, so that the bootloader writes it whole, zeros included. Without
     one, a program with nothing but zeros there starts with what the RAM held before. */
  .blood_task : {
    . = ALIGN(16);
    _blood_task_start = .;
    *(.data.__blood_arena_* .bss.__blood_arena_* .data.__blood_*deadline .bss.__blood_*deadline)
    *(.data.__blood_heap_allocs .bss.__blood_heap_allocs .data.__blood_heap_bytes .bss.__blood_heap_bytes)
    *(.data.__blood_buffer_copies .bss.__blood_buffer_copies .data.__blood_steps_left .bss.__blood_steps_left)
    *(.data.__blood_active_scope .bss.__blood_active_scope .data.__blood_fail .bss.__blood_fail)
    *(.data.__blood_trap_code .bss.__blood_trap_code .data.__blood_rt_tls .bss.__blood_rt_tls)
    *(.data.__blood_tls_tid .bss.__blood_tls_tid .data.__blood_wasm_errno .bss.__blood_wasm_errno)
    *(.data.__blood_dead_* .bss.__blood_dead_* .data.__blood_draining .bss.__blood_draining)
    *(.data.__blood_clon* .bss.__blood_clon*)
    LONG(0)
    *(.data.chip_dead_list .data.chip_clone_list)
    . = ALIGN(16);
    _blood_task_end = .;
  } > dram
  .data : { *(.data .data.* .dram1 .dram1.*) . = ALIGN(4); } > dram
  .bss (NOLOAD) : { . = ALIGN(16); _bss_start = .; *(.bss .bss.* COMMON) . = ALIGN(16); chip_pristine = .; . += SIZEOF(.blood_task); _bss_end = .; _radio_heap_start = .; } > dram
  /* PSRAM: the Blood work lists of each task, the kernel blocks that no DMA reads, the stacks of the
     network task and of the drivers (chip/kernel.blood gives their sizes), then the Blood heap. */
  _outer_lists = 0x3d840000;
  _outer_heap = 0x3d850000;
  _outer_stack = 0x3d870000;
  blood_heap = 0x3d8a0000;
  _heap_end = 0x3e000000;
  .text_gap (NOLOAD) : { . += ALIGN(_rodata_end - ORIGIN(drom) + 0x20, 0x10000); } > irom
  /* Literals stay next to their code: the radio libraries are too large for one literal pool. */
  .text : { *(.literal .text .literal.* .text.*) } > irom
  .rtc_fast.persistent (NOLOAD) : { *(.rtc_fast.persistent .rtc_fast.persistent.*) _rtc_fast_persistent_end = .; } > rtc
  /DISCARD/ : { *(.eh_frame*) *(.xt.prop*) *(.comment) }
}
/* The bootloader keeps the address of the running image in the last 16 bytes of the RTC fast memory. */
ASSERT(_rtc_fast_persistent_end <= 0x600ffff0, "RTC fast data reaches the memory reserved by the bootloader at 0x600ffff0")
/* The radio heap ends where the ROM keeps its data. */
ASSERT(_radio_heap_start <= 0x3fcc0000, "internal RAM leaves no room for the radio heap")
/* The kernel copies the runtime state twice at each switch: a work list in it would cost 2 KiB of internal RAM per task. */
ASSERT(_blood_task_end - _blood_task_start <= 1024, "the Blood runtime state has grown: move what is large to PSRAM")
