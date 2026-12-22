//! Region files and the in-memory region cache. Plain std only, so it builds and tests
//! without the Horizon SDK:
//! `rustc --edition 2024 --test src/cache.rs -o target/cache-tests && target/cache-tests`.
//!
//! A column is an opaque blob here: the game's own chunk NBT (`save::encode_with`: block
//! states packed in longs, biomes, sky and block light), zlib-compressed by the game-side
//! support module (src/game_side/bobby.rs), which also decodes it.
//!
//! Storage goes through [`Store`]; in the game that is `host.data_files()`, rooted at
//! `<game directory>/horizon-mod-data/bobby/`. Layout:
//! `<server>/<level>@<seed>/r.<rx>.<rz>.bin`, one region of 32 x 32 columns per file, each column
//! with the time it was last saved. Pruning removes columns from their region; an emptied
//! region stays as an empty file, because the data-file service cannot delete.
//!
//! Region format (little endian), version 2:
//!   b"BOBR" | u8 2 | u16 count | count x (u16 index z*32+x | u64 saved millis | u32 len | blob)
use std::collections::{BTreeMap, HashMap};
use std::io::{self, Read};

const REGION_MAGIC: &[u8; 4] = b"BOBR";
const VERSION: u8 = 2;
/// Entries per `list` page: the service's own maximum (`CONFIG_LIST_MAX`).
pub const LIST_PAGE: u32 = 1024;
/// Columns per region side.
pub const REGION: i32 = 32;

// ---------------------------------------------------------------- storage

/// One entry of a folder, as [`Store::list`] gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub len: u64,
    /// Milliseconds since the Unix epoch; 0 where the system doesn't say.
    pub modified_millis: u64,
}

/// The few file operations the cache needs, with `/`-separated paths relative to the mod's
/// data root. Implemented over `mod_api::ConfigFiles` in lib.rs and in memory for tests.
pub trait Store {
    /// The file's bytes; `None` where nothing is.
    fn read(&self, path: &str) -> Result<Option<Vec<u8>>, String>;
    /// Replaces the file atomically, making its folders.
    fn write(&self, path: &str, bytes: &[u8]) -> Result<(), String>;
    /// Entries of `folder` strictly after `after`, name order, at most `limit`; an empty page
    /// ends the walk. A missing folder lists nothing. `""` is the root.
    fn list(&self, folder: &str, after: Option<&str>, limit: u32) -> Result<Vec<Entry>, String>;
}

/// Every entry of `folder`, page by page.
fn list_all(store: &dyn Store, folder: &str) -> Result<Vec<Entry>, String> {
    let mut all = Vec::new();
    loop {
        let page = store.list(folder, all.last().map(|e: &Entry| e.name.as_str()), LIST_PAGE)?;
        if page.is_empty() {
            return Ok(all);
        }
        all.extend(page);
    }
}

/// One safe path component: `minecraft:overworld` becomes `minecraft_overworld`; anything
/// outside `[A-Za-z0-9.-]` becomes `_`. The service refuses names that are empty or end in
/// `.`, so those get a trailing `_`.
pub fn sanitize(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-') { c } else { '_' })
        .collect();
    if out.is_empty() || out.ends_with('.') {
        out.push('_');
    }
    out
}

// ---------------------------------------------------------------- keys

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ChunkKey {
    pub server: String,
    pub dimension: String,
    pub chunk: [i32; 2],
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RegionKey {
    pub server: String,
    pub dimension: String,
    pub region: [i32; 2],
}

impl ChunkKey {
    pub fn region(&self) -> RegionKey {
        RegionKey {
            server: self.server.clone(),
            dimension: self.dimension.clone(),
            region: [self.chunk[0].div_euclid(REGION), self.chunk[1].div_euclid(REGION)],
        }
    }

    /// The column's slot in its region, `z * 32 + x`.
    pub fn index(&self) -> u16 {
        (self.chunk[1].rem_euclid(REGION) * REGION + self.chunk[0].rem_euclid(REGION)) as u16
    }
}

impl RegionKey {
    pub fn path(&self) -> String {
        format!(
            "{}/{}/r.{}.{}.bin",
            sanitize(&self.server),
            sanitize(&self.dimension),
            self.region[0],
            self.region[1]
        )
    }
}

// ---------------------------------------------------------------- region format

/// A region's columns: slot to (saved millis, blob).
type Slots = BTreeMap<u16, (u64, Vec<u8>)>;

fn bad(m: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, m.to_owned())
}

fn take<const N: usize>(r: &mut &[u8]) -> io::Result<[u8; N]> {
    let mut b = [0; N];
    r.read_exact(&mut b)?;
    Ok(b)
}

fn take_bytes(r: &mut &[u8], n: usize) -> io::Result<Vec<u8>> {
    if r.len() < n {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    let (head, tail) = r.split_at(n);
    *r = tail;
    Ok(head.to_vec())
}

pub fn encode_region(slots: &Slots) -> Vec<u8> {
    let mut out = Vec::with_capacity(7 + slots.values().map(|(_, b)| 14 + b.len()).sum::<usize>());
    out.extend_from_slice(REGION_MAGIC);
    out.push(VERSION);
    out.extend_from_slice(&(slots.len() as u16).to_le_bytes());
    for (&index, (saved, bytes)) in slots {
        out.extend_from_slice(&index.to_le_bytes());
        out.extend_from_slice(&saved.to_le_bytes());
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(bytes);
    }
    out
}

/// An empty file is an emptied region.
pub fn decode_region(mut r: &[u8]) -> io::Result<Slots> {
    let mut slots = Slots::new();
    if r.is_empty() {
        return Ok(slots);
    }
    if &take::<4>(&mut r)? != REGION_MAGIC {
        return Err(bad("not a bobby region"));
    }
    if take::<1>(&mut r)?[0] != VERSION {
        return Err(bad("unsupported bobby region version"));
    }
    for _ in 0..u16::from_le_bytes(take(&mut r)?) {
        let index = u16::from_le_bytes(take(&mut r)?);
        if index as i32 >= REGION * REGION {
            return Err(bad("column slot out of range"));
        }
        let saved = u64::from_le_bytes(take(&mut r)?);
        let len = u32::from_le_bytes(take(&mut r)?) as usize;
        slots.insert(index, (saved, take_bytes(&mut r, len)?));
    }
    if !r.is_empty() {
        return Err(bad("trailing bytes after region"));
    }
    Ok(slots)
}

// ---------------------------------------------------------------- region cache

struct Region {
    slots: Slots,
    dirty: bool,
}

/// Regions read from or bound for the store. Saves land here and reach the store on
/// [`RegionCache::flush`], so a region file is rewritten once per flush, not once per column.
#[derive(Default)]
pub struct RegionCache {
    regions: HashMap<RegionKey, Region>,
}

impl RegionCache {
    fn region(&mut self, store: &dyn Store, key: &RegionKey) -> Result<&mut Region, String> {
        if !self.regions.contains_key(key) {
            let slots = match store.read(&key.path())? {
                None => Slots::new(),
                Some(bytes) => decode_region(&bytes).unwrap_or_else(|e| {
                    eprintln!("bobby: discarding unreadable {}: {e}", key.path());
                    Slots::new()
                }),
            };
            self.regions.insert(key.clone(), Region { slots, dirty: false });
        }
        Ok(self.regions.get_mut(key).expect("inserted above"))
    }

    pub fn save(&mut self, store: &dyn Store, key: &ChunkKey, blob: Vec<u8>, now_millis: u64) -> Result<(), String> {
        let region = self.region(store, &key.region())?;
        region.slots.insert(key.index(), (now_millis, blob));
        region.dirty = true;
        Ok(())
    }

    pub fn load(&mut self, store: &dyn Store, key: &ChunkKey) -> Result<Option<Vec<u8>>, String> {
        let region = self.region(store, &key.region())?;
        Ok(region.slots.get(&key.index()).map(|(_, blob)| blob.clone()))
    }

    /// Writes every changed region. Returns how many files were written.
    pub fn flush(&mut self, store: &dyn Store) -> Result<usize, String> {
        let mut written = 0;
        for (key, region) in self.regions.iter_mut().filter(|(_, r)| r.dirty) {
            let bytes = if region.slots.is_empty() { Vec::new() } else { encode_region(&region.slots) };
            store.write(&key.path(), &bytes)?;
            region.dirty = false;
            written += 1;
        }
        Ok(written)
    }

    /// Forgets clean regions `keep` says no to, bounding memory as the player moves.
    pub fn evict(&mut self, keep: impl Fn(&RegionKey) -> bool) {
        self.regions.retain(|k, r| r.dirty || keep(k));
    }

    /// Regions held in memory.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.regions.len()
    }

    /// Removes the server's columns not saved for `max_age_millis` (Bobby's "delete unused
    /// regions after days"). Flushes first, so the files are the whole truth, then rewrites
    /// each region that lost columns. Returns how many columns were removed.
    pub fn prune(&mut self, store: &dyn Store, server: &str, max_age_millis: u64, now_millis: u64) -> Result<usize, String> {
        self.flush(store)?;
        self.regions.retain(|k, _| k.server != server);
        let cutoff = now_millis.saturating_sub(max_age_millis);
        let folder_server = sanitize(server);
        let mut removed = 0;
        for dimension in list_all(store, &folder_server)? {
            if !dimension.is_dir {
                continue;
            }
            let folder = format!("{folder_server}/{}", dimension.name);
            for file in list_all(store, &folder)? {
                if file.is_dir || file.len == 0 || !(file.name.starts_with("r.") && file.name.ends_with(".bin")) {
                    continue;
                }
                let path = format!("{folder}/{}", file.name);
                let Some(bytes) = store.read(&path)? else { continue };
                let Ok(mut slots) = decode_region(&bytes) else { continue };
                let before = slots.len();
                slots.retain(|_, (saved, _)| *saved >= cutoff);
                if slots.len() != before {
                    removed += before - slots.len();
                    let out = if slots.is_empty() { Vec::new() } else { encode_region(&slots) };
                    store.write(&path, &out)?;
                }
            }
        }
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// Files in memory, with a clock the test sets.
    #[derive(Default)]
    struct MemStore {
        files: RefCell<BTreeMap<String, (Vec<u8>, u64)>>,
        now: Cell<u64>,
        writes: Cell<usize>,
    }

    impl Store for MemStore {
        fn read(&self, path: &str) -> Result<Option<Vec<u8>>, String> {
            Ok(self.files.borrow().get(path).map(|(b, _)| b.clone()))
        }
        fn write(&self, path: &str, bytes: &[u8]) -> Result<(), String> {
            self.writes.set(self.writes.get() + 1);
            self.files.borrow_mut().insert(path.to_owned(), (bytes.to_vec(), self.now.get()));
            Ok(())
        }
        fn list(&self, folder: &str, after: Option<&str>, limit: u32) -> Result<Vec<Entry>, String> {
            let prefix = if folder.is_empty() { String::new() } else { format!("{folder}/") };
            let mut entries: BTreeMap<String, Entry> = BTreeMap::new();
            for (path, (bytes, modified)) in self.files.borrow().iter() {
                let Some(rest) = path.strip_prefix(&prefix) else { continue };
                let (name, is_dir) = match rest.split_once('/') {
                    Some((dir, _)) => (dir, true),
                    None => (rest, false),
                };
                let len = if is_dir { 0 } else { bytes.len() as u64 };
                entries.insert(name.to_owned(), Entry { name: name.to_owned(), is_dir, len, modified_millis: *modified });
            }
            Ok(entries
                .into_values()
                .filter(|e| after.is_none_or(|a| e.name.as_str() > a))
                .take(limit as usize)
                .collect())
        }
    }

    fn key(x: i32, z: i32) -> ChunkKey {
        ChunkKey { server: "srv".into(), dimension: "minecraft:overworld@7".into(), chunk: [x, z] }
    }

    fn blob(x: i32) -> Vec<u8> {
        format!("column {x}").into_bytes()
    }

    #[test]
    fn region_round_trips_and_rejects_garbage() {
        let mut slots = Slots::new();
        slots.insert(0, (5, blob(0)));
        slots.insert(1023, (6, vec![]));
        let bytes = encode_region(&slots);
        assert_eq!(decode_region(&bytes).unwrap(), slots);
        assert!(decode_region(&bytes[..bytes.len() - 1]).is_err());
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(decode_region(&longer).is_err());
        assert!(decode_region(b"nope").is_err());
        assert!(decode_region(b"").unwrap().is_empty());
    }

    #[test]
    fn keys_map_to_regions() {
        assert_eq!(key(-1, 33).region().region, [-1, 1]);
        assert_eq!(key(-1, 33).index(), 32 + 31);
        assert_eq!(key(-1, 33).region().path(), "srv/minecraft_overworld_7/r.-1.1.bin");
        assert_eq!(sanitize("mc.example.net:25565"), "mc.example.net_25565");
        assert_eq!(sanitize(""), "_");
        assert_eq!(sanitize("host."), "host._");
    }

    #[test]
    fn saves_batch_into_one_write_per_region() {
        let store = MemStore::default();
        let mut cache = RegionCache::default();
        for x in 0..10 {
            cache.save(&store, &key(x, 0), blob(x), 1).unwrap();
        }
        cache.save(&store, &key(40, 0), blob(40), 1).unwrap();
        assert_eq!(store.writes.get(), 0, "nothing written before flush");
        assert_eq!(cache.flush(&store).unwrap(), 2);
        assert_eq!(cache.flush(&store).unwrap(), 0, "clean after flush");

        // A fresh cache reads what the first one wrote.
        let mut again = RegionCache::default();
        assert_eq!(again.load(&store, &key(3, 0)).unwrap(), Some(blob(3)));
        assert_eq!(again.load(&store, &key(11, 0)).unwrap(), None);
        assert_eq!(again.load(&store, &key(40, 0)).unwrap(), Some(blob(40)));
    }

    #[test]
    fn evict_keeps_dirty_regions() {
        let store = MemStore::default();
        let mut cache = RegionCache::default();
        cache.save(&store, &key(0, 0), blob(0), 1).unwrap();
        cache.evict(|_| false);
        assert_eq!(cache.len(), 1, "dirty region survives");
        cache.flush(&store).unwrap();
        cache.evict(|_| false);
        assert_eq!(cache.len(), 0);
    }

    #[test]
    fn prune_removes_old_columns_inside_regions() {
        const DAY: u64 = 86_400_000;
        let store = MemStore::default();
        let mut cache = RegionCache::default();
        cache.save(&store, &key(0, 0), blob(0), 10 * DAY).unwrap();
        cache.save(&store, &key(1, 0), blob(1), 20 * DAY).unwrap();
        cache.save(&store, &key(64, 0), blob(64), 10 * DAY).unwrap();
        store.write("srv/minecraft_overworld_7/notes.txt", b"keep").unwrap();

        assert_eq!(cache.prune(&store, "srv", 7 * DAY, 20 * DAY).unwrap(), 2);
        assert_eq!(cache.load(&store, &key(0, 0)).unwrap(), None, "old column removed");
        assert_eq!(cache.load(&store, &key(1, 0)).unwrap(), Some(blob(1)), "fresh column kept");
        assert_eq!(store.read("srv/minecraft_overworld_7/r.2.0.bin").unwrap().unwrap().len(), 0, "emptied region");
        assert_eq!(store.read("srv/minecraft_overworld_7/notes.txt").unwrap().unwrap(), b"keep");
        assert_eq!(cache.prune(&store, "srv", 7 * DAY, 20 * DAY).unwrap(), 0);
        assert_eq!(cache.prune(&store, "no-such-server", 0, 40 * DAY).unwrap(), 0);
    }

    #[test]
    fn list_all_walks_every_page() {
        let store = MemStore::default();
        for x in 0..(LIST_PAGE as i32 + 5) {
            store.write(&format!("d/f{x:05}"), b"x").unwrap();
        }
        assert_eq!(list_all(&store, "d").unwrap().len(), LIST_PAGE as usize + 5);
    }
}
