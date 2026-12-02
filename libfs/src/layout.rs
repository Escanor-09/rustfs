pub const BLOCK_SIZE: u64 = 4096;
pub const MAGIC: u32 = 0x52465301;
pub const INODE_SIZE: u64 = 256;
pub const ROOT_INODE: u32 = 2;

//Flie types for DirEntry.file_tye
pub const FT_REGULAR: u8 = 1;
pub const FT_DIRECTORY: u8 = 2;
pub const FT_SYMLINK: u8 = 7;

//for journal
pub const JOURNAL_MAGIC: u32 = 0x4A524E4C;
pub const MAX_JOURNAL_BLOCKS: usize = 4;

//Struct of the Superblock which contains the information of all the blocks
//#[] is an attribute syntax
//#[repr(C)] tells the program use C- compatible memory layout for this type
#[repr(C)]
#[derive(Copy, Clone)]
pub struct Superblock {
    pub magic: u32,
    pub block_size: u32,
    pub total_blocks: u64,
    pub total_inodes: u64,
    pub free_blocks: u64,
    pub free_inodes: u64,
    pub inode_bitmap_block: u64,
    pub data_bitmap_block: u64,
    pub inode_table_block: u64,
    pub journal_start_block: u64,
    pub data_start_block: u64,
    //Fields are 2 x u32 + 9 x u64 = 80 bytes (no hidden padding: the two u32s
    //fill the first 8 bytes, so every u64 is already 8-aligned). 80 + 4016 = 4096.
    //With 3996 the struct was 4076 bytes, rounded up to 4080 by repr(C)
    //tail padding, so it was 16 bytes short of a block.
    pub _padding: [u8; 4016],
}

//The superblock fills block 0 exactly. If a field is added or the padding
//drifts, refuse to compile.
const _: () = assert!(std::mem::size_of::<Superblock>() == BLOCK_SIZE as usize);

//Inode Table Struct
#[repr(C)]
#[derive(Copy, Clone)]
pub struct Inode {
    pub mode: u32,            //file type + persmissions
    pub uid: u32,             //owner user id
    pub gid: u32,             //owner group id
    pub size: u64,            //filesize in bytes
    pub ctime: u64,           //last status change time
    pub atime: u64,           //last access time
    pub mtime: u64,           //last modified time
    pub hard_links: u32,      //number of directory entries pointing here
    pub direct: [u64; 12],    //direct block pointers
    pub indirect: u64,        //single indirect block pointer
    pub double_indirect: u64, //double indirect pointer
    //#[repr(C)] inserts 8 hidden bytes: 4 after `gid` (so `size` starts on an
    //8-byte boundary) and 4 after `hard_links` (so `direct` does too).
    //Fields + hidden padding = 168 bytes, so 88 more makes exactly 256.
    //With 96 the struct was 264 bytes and every write spilled 8 bytes into
    //the next inode's `mode` and `uid` (and past the block for slot 15).
    pub _padding: [u8; 88],
}

//Every inode slot on disk is INODE_SIZE bytes. If a field is added or
//reordered and the struct size drifts, refuse to compile.
const _: () = assert!(std::mem::size_of::<Inode>() == INODE_SIZE as usize);

//Directory Entry
#[repr(C)]
#[derive(Copy, Clone)]
pub struct DirEntryHeader {
    pub inode: u32, //which inode entry this entry points to
    pub rec_len: u16,
    pub name_len: u8,  //length of the filename
    pub file_type: u8, //file or directory
}

#[repr(C)]
#[derive(Copy, Clone)]
pub struct JournalHeader {
    pub magic: u32,
    pub commited: u8,
    pub num_blocks: u8,
    pub _padding: [u8; 2],
    pub block_numbers: [u64; 4],
}
