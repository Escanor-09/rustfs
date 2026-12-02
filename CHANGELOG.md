# Changelog

Every change to the code is recorded here. Each entry says what was wrong, why it happened, what changed, and how it was verified.

---

## Unreleased

### Fixed: `Superblock` was 4080 bytes instead of 4096; added a compile-time size check

**Date:** 2026-12-01
**Files:** `libfs/src/layout.rs`, `mkfs/src/main.rs`
**Status:** Verified (builds; unit tests 7/7). No change in behaviour.

#### The problem

The superblock is meant to fill block 0 exactly, but its `_padding` was sized by hand and the number was wrong:

```
magic u32, block_size u32      0..8     (the two u32s fill 8 bytes, so no hidden padding)
9 × u64 (total_blocks … data_start_block)   8..80
_padding [u8; 3996]           80..4076  ← should have been 4016
  [4 hidden bytes]          4076..4080  repr(C) rounds the size up to a multiple of 8
```

`size_of::<Superblock>()` was **4080**, 16 bytes short of a block. The value 3996 had been there since the first commit and doesn't follow from the field sizes.

#### Why it was harmless, and why it was still worth fixing

Every read and write copies the struct into or out of a zeroed `[u8; 4096]` buffer (`ptr::read` / `ptr::write`, or `copy_from_slice` of `size_of::<Superblock>()` bytes). 4080 fits in 4096, so the last 16 bytes of block 0 just stayed zero. Nothing was corrupted.

It's the same kind of mistake as the `Inode` padding bug below, which did corrupt data. That fix added a size assert for `Inode` only. Without one for `Superblock`, a future field added with too much padding would make the struct bigger than 4096, and every superblock write would overflow the block buffer (undefined behaviour) without any warning.

#### The fix

1. **`libfs/src/layout.rs`:** `_padding: [u8; 3996]` → `[u8; 4016]` (80 + 4016 = 4096), with a comment showing the arithmetic.
2. **Compile-time size check** below the struct, the same style as the one on `Inode`:
   ```rust
   const _: () = assert!(std::mem::size_of::<Superblock>() == BLOCK_SIZE as usize);
   ```
3. **`mkfs/src/main.rs`:** the one `Superblock` constructor, `_padding: [0u8; 3996]` → `[0u8; 4016]`.

**On-disk compatibility:** every field keeps the same offset; only unused padding at the end grew. Existing images have zeros in those 16 bytes, so they still mount and pass fsck.

#### Verification

- `cargo build --release --workspace --all-targets`: builds, so the new assert holds.
- `cargo test --workspace`: **7 passed, 0 failed**.

---

### Fixed: every inode write overwrote the next inode's `mode` and `uid`

**Date:** 2026-11-16
**Files:** `libfs/src/layout.rs`, `libfs/src/inode.rs`, `mkfs/src/main.rs`, `rustfs/src/main.rs`, `libfs/examples/bench_dir_lookup.rs`
**Status:** Verified (unit tests + end-to-end reproduction, before and after)

#### The problem

Inode slots on disk are `INODE_SIZE` = **256 bytes**, but `struct Inode` was **264 bytes**. `#[repr(C)]` puts every `u64` on an 8-byte boundary, so the compiler adds hidden padding the `_padding` field did not account for:

```
mode u32, uid u32, gid u32      0..12
  [4 hidden bytes]             12..16   size (u64) must start at a multiple of 8
size, ctime, atime, mtime      16..48
hard_links u32                 48..52
  [4 hidden bytes]             52..56   direct[] (u64) must start at a multiple of 8
direct[12], indirect, d_ind    56..168
_padding [u8; 96]             168..264  ← should have been 88
```

`write_inode` and the inode writes in `create`/`mkdir`/`symlink` copy the whole struct with `ptr::write`, so every write was 264 bytes into a 256-byte slot:

- **Slots 0–14:** the last 8 bytes landed on the **first 8 bytes of the next inode**, which hold its `mode` (file type and permissions) and `uid`.
- **Slot 15** (offset 3840): 3840 + 264 = 4104, so the write went **8 bytes past the 4 KiB block buffer**. `read_inode` read 8 bytes past it too. Both are undefined behaviour.

#### Why it went unnoticed

- **Read, modify, write updates restored the neighbour.** `read_inode` also reads 264 bytes, so the end of `_padding` holds the next inode's current `mode`/`uid`, and `write_inode` writes the same values back. The `dd` benchmark only does this kind of update, so it couldn't show the bug, and old and new code both had it.
- **New inodes were always followed by free ones.** A newly built inode has zero padding, which wipes the next slot. On a fresh image inodes are handed out in order (3, 4, 5…), so the wiped slot was always unused.
- It is a correctness bug, not a speed bug: 8 extra bytes per write cost nothing measurable.

#### How it was reproduced (before the fix)

Inode N is at byte `12288 + 256 × N` in the image (inode table starts at block 3), so inode 4 is at 13312.

```bash
touch /tmp/mnt/a; mkdir /tmp/mnt/d    # a = inode 3, d = inode 4
# unmount → xxd -s 13312 -l 8 myfs.img →  fd41 0000 e803 0000   (dir 0o40775, uid 1000)
rm /tmp/mnt/a; touch /tmp/mnt/c       # c reuses inode 3; its zero padding hits inode 4
# unmount → xxd -s 13312 -l 8 myfs.img →  0000 0000 0000 0000   (mode and uid wiped)
```

After remounting:

```
---------- 2 root  hemal 4096 Nov 16 18:31 d      ← was drwxrwxr-x hemal
bash: cd: /tmp/mnt/d: Not a directory
```

- `gid` (bytes 8–12) survived, which shows exactly 8 bytes were overwritten.
- The directory's data block and entries were intact but could no longer be reached.
- **fsck reported the wrong cause:** `root inode has hard_links = 3 but expected 2` and `inode 4 has hard_links = 2 but expected 1`. The stored link counts were correct. fsck no longer saw inode 4 as a directory, so it didn't count its `.` and `..`. A repair that "fixed" those counts would have made the damage worse.

#### What could have happened

Any user could trigger it with ordinary `rm` and create commands. Files and directories whose inode came right after a reused one lost their type and owner after a remount. A directory became an unreadable root-owned file and its contents were cut off. The 8-byte write past the buffer at slot 15 could, after a compiler or code change, overwrite a live stack variable and crash in an unrelated place.

#### The fix

1. **`libfs/src/layout.rs`:** `_padding: [u8; 96]` → `[u8; 88]`, with a comment explaining where the hidden 8 bytes come from.
2. **Compile-time size check** below the struct:
   ```rust
   const _: () = assert!(std::mem::size_of::<Inode>() == INODE_SIZE as usize);
   ```
   If a field is ever added or reordered and the size drifts, the build fails instead of corrupting disks.
3. **Every inode constructor** updated from `[0u8; 96]` to `[0u8; 88]`: `rustfs/src/main.rs` (3 places: create, mkdir, symlink), `mkfs/src/main.rs` (root inode), `libfs/examples/bench_dir_lookup.rs`.

**On-disk compatibility:** every field keeps the same offset; only unused padding at the end of the struct got shorter. Existing images still open. **Images already damaged are not repaired**: an inode whose `mode` was wiped stays wiped.

#### Tests added (`libfs/src/inode.rs`)

| Test | Checks | Old code | New code |
|---|---|---|---|
| `inode_is_exactly_one_slot` | `size_of::<Inode>() == 256` | FAILED (264) | ok |
| `new_inode_does_not_overwrite_next_inode` | Write a directory into inode 4, then a new file into inode 3; inode 4's `mode`/`uid` unchanged | FAILED (`mode` = 0) | ok |
| `every_slot_in_a_block_round_trips` | Write all 16 slots of a block **in reverse order** (including slot 15) and read each back | FAILED | ok |

The "old code" column was produced by running the new tests against `HEAD` in a separate `git worktree`. The slot test writes in reverse because in increasing order each write re-stamps the bytes the previous one spilled onto, which hides the bug.

#### Verification (after the fix)

- `cargo test -p libfs`: **7 passed, 0 failed**.
- Same end-to-end sequence on a fresh image (release build, image on ext4):
  ```
  after mkdir d:          fd41 0000 e803 0000
  after rm a + touch c:   fd41 0000 e803 0000     ← unchanged
  drwxrwxr-x 2 hemal hemal 4096 … d
  cd d: OK
  fsck: FileSystem is CONSISTENT. No errors found.
  ```


---

### Fixed: allocator handed out inodes and data blocks that don't exist

**Date:** 2026-11-16
**Files:** `libfs/src/bitmap.rs`, `rustfs/src/main.rs`, `README.md`

#### The problem

A bitmap occupies one whole block, which is 4096 bytes or **32,768 bits**. The filesystem tracks fewer objects than that:

| Bitmap | Bits in block | Real objects | Source |
|---|---|---|---|
| Inode bitmap (block 1) | 32,768 | **2,048** inodes | `superblock.total_inodes` (128 table blocks × 16) |
| Data bitmap (block 2) | 32,768 | **25,461** data blocks | `total_blocks − data_start_block` (25,600 − 139) |

`Bitmap::alloc()` searched all 32,768 bits. When every real object was in use, it kept going and returned the first bit past the end, such as inode **2048**. That bit really is 0, but only because no inode 2048 exists to ever use it. The `None` branch in each caller, which replies `ENOSPC` ("No space left on device"), was effectively never reached.

#### What happened as a result

**The 2,049th inode** (from `create`, `mkdir` or `symlink`):

- Inode 2048 maps to block `3 + 2048/16 = 131`, which is the **journal header**, not the inode table (blocks 3–130).
- Before that write, `free_inodes -= 1` runs while `free_inodes` is already 0:
  - **Debug build** (`cargo run`): integer overflow panics and the FUSE daemon crashes. Dirty blocks still in the cache are lost.
  - **Release build**: the value wraps to `u64::MAX` and the code keeps going. The inode is written into block 131, then `commit_complete()` zeroes block 131. The file appears in `ls`, but `stat` returns `ENOENT`, and the superblock's free-inode count is corrupt.

**Data block 25,461 and beyond** (from `write`):

- `alloc_data_block` returned block numbers at or above 25,600, which is past the end of the 100 MiB image. A write there grows the image file. A later read past the old end fails `read_exact`, and the `unwrap()` panics.

#### Root cause

The allocator didn't know how many objects the bitmap actually tracks. That count is stored in the superblock, but nothing passed it to `alloc()`.

#### The fix

`Bitmap::alloc` now takes a `limit` and only considers bits `0..limit`:

```rust
// before
pub fn alloc(&mut self) -> Option<u64>
// after
pub fn alloc(&mut self, limit: u64) -> Option<u64>
```

- It returns `None` when every bit below `limit` is set.
- It bounds the partial last byte correctly when `limit` isn't a multiple of 8 (25,461 isn't).
- It clamps `limit` to 32,768, so a corrupt superblock can't cause an out-of-range index.

Each caller in `rustfs/src/main.rs` passes the real count:

| Caller | Line (approx.) | Limit passed |
|---|---|---|
| `alloc_data_block` | 85 | `superblock.total_blocks − superblock.data_start_block` |
| `create` | 598 | `superblock.total_inodes` |
| `mkdir` | 816 | `superblock.total_inodes` |
| `symlink` | 1195 | `superblock.total_inodes` |

The existing `None` branches now run, so a full filesystem returns `ENOSPC` (or `EFBIG` from `write`). In `alloc_data_block` the `?` returns before `free_blocks -= 1`, so the counter can no longer underflow either.

The `alloc` line in `README.md` was updated to match the new signature.

#### Tests added (`libfs/src/bitmap.rs`)

| Test | Checks |
|---|---|
| `alloc_stops_at_limit` | Inodes 0–2047 are allocated in order, then the 2,049th call returns `None` and bit 2048 stays clear. |
| `alloc_limit_not_multiple_of_8` | With a limit of 25,461, bits 25,456–25,460 are allocated and the call after that returns `None`, even though bits 25,461–25,463 are 0. |
| `free_bit_is_reused` | With inodes 0–2 reserved (as mkfs does), allocation starts at 3, and a freed bit is handed out again (first-fit). |

#### Verification status

**Verified on 2026-11-16** (Linux, cargo 1.96.0, clean build):

- `cargo test -p libfs`: `alloc_stops_at_limit`, `alloc_limit_not_multiple_of_8` and `free_bit_is_reused` all pass.
- End to end, creating files until every inode is used stops with `No space left on device` instead of crashing the daemon, and `fsck` afterwards reports `free_inodes 0` and **CONSISTENT**.

#### Known remaining issues (not fixed by this change)

- `mkdir` allocates the inode before the data block. If the data block allocation then fails, the inode stays marked used but is unreachable. fsck reports it as an orphaned inode.
- The `Inode` struct was 264 bytes under `#[repr(C)]`, but inode slots are 256 bytes. Fixed in the entry above.
