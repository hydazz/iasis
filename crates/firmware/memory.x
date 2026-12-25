MEMORY
{
  /* Reserve the last 32 flash sectors (4 KiB each): 16 for presets, then 16 for hub settings. */
  FLASH : ORIGIN = 0x10000000, LENGTH = 1920K
  RAM   : ORIGIN = 0x20000000, LENGTH = 512K
}

/* Based on Embassy's RP235x linker layout (Apache-2.0).
 * https://github.com/embassy-rs/embassy/blob/main/examples/rp235x/memory.x
 */
SECTIONS
{
  .boot_info : ALIGN(4)
  {
    KEEP(*(.boot_info));
  } > FLASH

  /* The updater verifies the body before writing sector 0 in address order.
     Keep code in the body and the ROM image definition on the last page. */
  .start_block ORIGIN(FLASH) + 4096 - 256 :
  {
    __start_block_addr = .;
    KEEP(*(.start_block));
  } > FLASH
} INSERT AFTER .vector_table;

_stext = ORIGIN(FLASH) + 4096;

SECTIONS
{
  .note.gnu.build-id : ALIGN(4)
  {
    KEEP(*(.note.gnu.build-id))
  } > FLASH
  /* Skip the ELF note header and padded GNU name to reach the SHA-1 build ID. */
  __iasis_build_id = ADDR(.note.gnu.build-id) + 16;

  .bi_entries : ALIGN(4)
  {
    __bi_entries_start = .;
    KEEP(*(.bi_entries));
    . = ALIGN(4);
    __bi_entries_end = .;
  } > FLASH
} INSERT AFTER .text;

SECTIONS
{
  .end_block : ALIGN(4)
  {
    __end_block_addr = .;
    KEEP(*(.end_block));
  } > FLASH
} INSERT AFTER .uninit;

PROVIDE(start_to_end = __end_block_addr - __start_block_addr);
PROVIDE(end_to_start = __start_block_addr - __end_block_addr);
ASSERT(SIZEOF(.start_block) > 0 && SIZEOF(.start_block) <= 256,
       "RP2350 image definition must fit the last page of the first sector");
ASSERT(SIZEOF(.note.gnu.build-id) == 36, "expected a GNU SHA-1 build ID");
