//! Every folder of the scanned home directory with the bytes of its own files,
//! so a change in one folder is re-read alone instead of rescanning the disk.
//! The tree is kept on disk between launches together with the FSEvents id at
//! which it was taken (see `fsevents.rs`).
use rayon::prelude::*;
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, BufReader, BufWriter, Read, Write},
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};

/// Files below this size never make the "largest" or "stale" lists.
pub const MIN_FILE: u64 = 10 * 1024 * 1024;
/// Marks the root's parent and detached subtrees.
const NONE: u32 = u32::MAX;
const DEAD: u32 = u32::MAX - 1;
const MAGIC: &[u8; 8] = b"TMDISK01";

#[derive(Debug, Clone)]
pub struct BigFile {
    pub name: Box<str>,
    pub size: u64,
    /// Latest of last access and last change, unix seconds.
    pub used: Option<i64>,
    pub modified: Option<i64>,
}

#[derive(Debug)]
pub struct Node {
    pub name: Box<str>,
    pub parent: u32,
    /// Bytes of the files directly in this folder.
    pub own: u64,
    pub total: u64,
    pub children: Vec<u32>,
}

/// A freshly walked folder before it is put into the tree.
#[derive(Debug, Default)]
pub struct Scanned {
    pub name: Box<str>,
    pub own: u64,
    pub big: Vec<BigFile>,
    pub children: Vec<Scanned>,
}

#[derive(Debug)]
pub struct Tree {
    pub root: PathBuf,
    pub nodes: Vec<Node>,
    /// Large files by the folder that holds them.
    pub big: HashMap<u32, Vec<BigFile>>,
    /// FSEvents id taken just before the data was read.
    pub event_id: u64,
    pub journal: Option<[u8; 16]>,
    pub finished_at: i64,
}

pub fn unix(time: io::Result<SystemTime>) -> Option<i64> {
    time.ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
}

/// Space the file really takes: sparse files, clones and iCloud placeholders
/// report a logical length far from what freeing them would give back.
pub fn allocated(meta: &fs::Metadata) -> u64 {
    meta.blocks().saturating_mul(512)
}

fn big_file(name: Box<str>, meta: &fs::Metadata, size: u64) -> BigFile {
    let modified = unix(meta.modified());
    let accessed = unix(meta.accessed());
    BigFile {
        name,
        size,
        used: match (accessed, modified) {
            (Some(a), Some(m)) => Some(a.max(m)),
            (a, m) => a.or(m),
        },
        modified,
    }
}

pub struct Walker<'a> {
    pub root: &'a Path,
    pub root_dev: u64,
    pub skip: &'a HashSet<PathBuf>,
    pub cancel: &'a AtomicBool,
    pub files: AtomicU64,
    pub bytes: AtomicU64,
    pub errors: AtomicU64,
    pub current: Mutex<String>,
}

/// One folder's direct contents.
pub struct Listing {
    pub own: u64,
    pub big: Vec<BigFile>,
    pub subdirs: Vec<(Box<str>, PathBuf)>,
}

impl<'a> Walker<'a> {
    pub fn new(
        root: &'a Path,
        skip: &'a HashSet<PathBuf>,
        cancel: &'a AtomicBool,
    ) -> io::Result<Self> {
        Ok(Self {
            root,
            root_dev: fs::metadata(root)?.dev(),
            skip,
            cancel,
            files: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            errors: AtomicU64::new(0),
            current: Mutex::new(String::new()),
        })
    }

    pub fn list(&self, dir: &Path) -> io::Result<Listing> {
        let entries = fs::read_dir(dir)?;
        let mut listing = Listing {
            own: 0,
            big: Vec::new(),
            subdirs: Vec::new(),
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            // DirEntry::metadata is lstat: never follows links out of the tree.
            let Ok(meta) = entry.metadata() else { continue };
            let name: Box<str> = entry.file_name().to_string_lossy().into();
            if kind.is_dir() {
                let path = entry.path();
                if meta.dev() == self.root_dev && !self.skip.contains(&path) {
                    listing.subdirs.push((name, path));
                }
                continue;
            }
            let size = allocated(&meta);
            listing.own += size;
            self.files.fetch_add(1, Ordering::Relaxed);
            self.bytes.fetch_add(size, Ordering::Relaxed);
            if size >= MIN_FILE {
                listing.big.push(big_file(name, &meta, size));
            }
        }
        Ok(listing)
    }

    /// The whole subtree under `dir`, in parallel on the current rayon pool.
    pub fn walk(&self, dir: &Path, name: Box<str>, depth: usize) -> Scanned {
        if self.cancel.load(Ordering::Relaxed) {
            return Scanned {
                name,
                ..Scanned::default()
            };
        }
        if depth <= 3 {
            if let Ok(mut current) = self.current.lock() {
                *current = dir
                    .strip_prefix(self.root)
                    .unwrap_or(dir)
                    .to_string_lossy()
                    .into_owned();
            }
        }
        let listing = match self.list(dir) {
            Ok(listing) => listing,
            Err(_) => {
                self.errors.fetch_add(1, Ordering::Relaxed);
                return Scanned {
                    name,
                    ..Scanned::default()
                };
            }
        };
        let children = listing
            .subdirs
            .par_iter()
            .map(|(child, path)| self.walk(path, child.clone(), depth + 1))
            .collect();
        Scanned {
            name,
            own: listing.own,
            big: listing.big,
            children,
        }
    }
}

impl Tree {
    pub fn from_scan(
        root: PathBuf,
        scanned: Scanned,
        event_id: u64,
        journal: Option<[u8; 16]>,
        finished_at: i64,
    ) -> Self {
        let mut tree = Self {
            root,
            nodes: Vec::new(),
            big: HashMap::new(),
            event_id,
            journal,
            finished_at,
        };
        tree.graft(NONE, scanned);
        tree.recompute();
        tree
    }

    /// Children always get higher indices than their parent, which lets
    /// `recompute` sum totals in a single reverse pass.
    pub fn graft(&mut self, parent: u32, scanned: Scanned) -> u32 {
        let index = self.nodes.len() as u32;
        self.nodes.push(Node {
            name: scanned.name,
            parent,
            own: scanned.own,
            total: 0,
            children: Vec::with_capacity(scanned.children.len()),
        });
        if parent != NONE {
            self.nodes[parent as usize].children.push(index);
        }
        if !scanned.big.is_empty() {
            self.big.insert(index, scanned.big);
        }
        for child in scanned.children {
            self.graft(index, child);
        }
        index
    }

    pub fn detach(&mut self, index: u32) {
        let parent = self.nodes[index as usize].parent;
        if parent < DEAD {
            self.nodes[parent as usize].children.retain(|&c| c != index);
        }
        let mut stack = vec![index];
        while let Some(i) = stack.pop() {
            let node = &mut self.nodes[i as usize];
            node.parent = DEAD;
            stack.extend(node.children.drain(..));
            self.big.remove(&i);
        }
    }

    pub fn recompute(&mut self) {
        for i in (0..self.nodes.len()).rev() {
            let node = &self.nodes[i];
            if node.parent == DEAD {
                continue;
            }
            let total = node.own
                + node
                    .children
                    .iter()
                    .map(|&c| self.nodes[c as usize].total)
                    .sum::<u64>();
            self.nodes[i].total = total;
        }
    }

    pub fn child(&self, index: u32, name: &str) -> Option<u32> {
        self.nodes[index as usize]
            .children
            .iter()
            .copied()
            .find(|&c| &*self.nodes[c as usize].name == name)
    }

    /// The node for `path`, or the deepest folder above it that the tree has.
    pub fn locate(&self, path: &Path) -> Option<(u32, bool)> {
        let rel = path.strip_prefix(&self.root).ok()?;
        if self.nodes.is_empty() {
            return None;
        }
        let mut index = 0;
        for component in rel.components() {
            let Component::Normal(name) = component else {
                return None;
            };
            match self.child(index, &name.to_string_lossy()) {
                Some(next) => index = next,
                None => return Some((index, false)),
            }
        }
        Some((index, true))
    }

    pub fn find(&self, path: &Path) -> Option<u32> {
        self.locate(path)
            .filter(|&(_, exact)| exact)
            .map(|(i, _)| i)
    }

    pub fn path_of(&self, index: u32) -> PathBuf {
        let mut names = Vec::new();
        let mut i = index;
        while i != 0 && i < DEAD {
            let node = &self.nodes[i as usize];
            names.push(&*node.name);
            i = node.parent;
        }
        let mut path = self.root.clone();
        path.extend(names.iter().rev());
        path
    }

    pub fn alive(&self, index: u32) -> bool {
        self.nodes[index as usize].parent != DEAD
    }

    /// Reflect a deleted file or folder without touching the disk.
    pub fn forget(&mut self, path: &Path, size: u64) {
        if let Some(index) = self.find(path) {
            if index != 0 {
                self.detach(index);
            }
        } else if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
            if let Some(dir) = self.find(parent) {
                let name = name.to_string_lossy();
                if let Some(list) = self.big.get_mut(&dir) {
                    list.retain(|b| *b.name != *name);
                }
                let node = &mut self.nodes[dir as usize];
                node.own = node.own.saturating_sub(size);
            }
        }
        self.recompute();
    }

    pub fn live_nodes(&self) -> usize {
        self.nodes.iter().filter(|n| n.parent != DEAD).count()
    }

    // --- Persistence: a compact binary file, rewritten in tree order so that
    // detached nodes are dropped and indices stay parent-first.

    pub fn save(&self, file: &Path) -> io::Result<()> {
        let tmp = file.with_extension("tmp");
        {
            let mut w = BufWriter::new(fs::File::create(&tmp)?);
            w.write_all(MAGIC)?;
            write_bytes(&mut w, self.root.as_os_str().as_encoded_bytes())?;
            w.write_all(&self.event_id.to_le_bytes())?;
            match self.journal {
                Some(uuid) => {
                    w.write_all(&[1])?;
                    w.write_all(&uuid)?;
                }
                None => w.write_all(&[0])?,
            }
            w.write_all(&self.finished_at.to_le_bytes())?;
            let mut order = Vec::with_capacity(self.nodes.len());
            let mut remap = HashMap::with_capacity(self.nodes.len());
            if !self.nodes.is_empty() {
                let mut stack = vec![0u32];
                while let Some(i) = stack.pop() {
                    remap.insert(i, order.len() as u32);
                    order.push(i);
                    stack.extend(self.nodes[i as usize].children.iter().rev());
                }
            }
            w.write_all(&(order.len() as u32).to_le_bytes())?;
            for &i in &order {
                let node = &self.nodes[i as usize];
                let parent = if i == 0 { NONE } else { remap[&node.parent] };
                w.write_all(&parent.to_le_bytes())?;
                w.write_all(&node.own.to_le_bytes())?;
                write_bytes(&mut w, node.name.as_bytes())?;
            }
            let big: Vec<_> = self
                .big
                .iter()
                .filter_map(|(dir, list)| remap.get(dir).map(|&d| (d, list)))
                .collect();
            w.write_all(&(big.iter().map(|(_, l)| l.len()).sum::<usize>() as u32).to_le_bytes())?;
            for (dir, list) in big {
                for file in list {
                    w.write_all(&dir.to_le_bytes())?;
                    w.write_all(&file.size.to_le_bytes())?;
                    w.write_all(&file.used.unwrap_or(i64::MIN).to_le_bytes())?;
                    w.write_all(&file.modified.unwrap_or(i64::MIN).to_le_bytes())?;
                    write_bytes(&mut w, file.name.as_bytes())?;
                }
            }
            w.flush()?;
        }
        fs::rename(tmp, file)
    }

    pub fn load(file: &Path) -> io::Result<Self> {
        let mut r = BufReader::new(fs::File::open(file)?);
        let mut magic = [0; 8];
        r.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                crate::tr!("другая версия"),
            ));
        }
        let root = PathBuf::from(String::from_utf8_lossy(&read_bytes(&mut r)?).into_owned());
        let event_id = read_u64(&mut r)?;
        let mut flag = [0; 1];
        r.read_exact(&mut flag)?;
        let journal = if flag[0] == 1 {
            let mut uuid = [0; 16];
            r.read_exact(&mut uuid)?;
            Some(uuid)
        } else {
            None
        };
        let finished_at = read_u64(&mut r)? as i64;
        let count = read_u32(&mut r)? as usize;
        let mut tree = Self {
            root,
            nodes: Vec::with_capacity(count),
            big: HashMap::new(),
            event_id,
            journal,
            finished_at,
        };
        for i in 0..count {
            let parent = read_u32(&mut r)?;
            let own = read_u64(&mut r)?;
            let name: Box<str> = String::from_utf8_lossy(&read_bytes(&mut r)?).into();
            if parent != NONE {
                if parent as usize >= i {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        crate::tr!("порядок узлов"),
                    ));
                }
                tree.nodes[parent as usize].children.push(i as u32);
            }
            tree.nodes.push(Node {
                name,
                parent,
                own,
                total: 0,
                children: Vec::new(),
            });
        }
        let files = read_u32(&mut r)?;
        for _ in 0..files {
            let dir = read_u32(&mut r)?;
            let size = read_u64(&mut r)?;
            let used = read_u64(&mut r)? as i64;
            let modified = read_u64(&mut r)? as i64;
            let name: Box<str> = String::from_utf8_lossy(&read_bytes(&mut r)?).into();
            if dir as usize >= count {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    crate::tr!("файл вне дерева"),
                ));
            }
            tree.big.entry(dir).or_default().push(BigFile {
                name,
                size,
                used: (used != i64::MIN).then_some(used),
                modified: (modified != i64::MIN).then_some(modified),
            });
        }
        tree.recompute();
        Ok(tree)
    }
}

fn write_bytes(w: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    w.write_all(&(bytes.len() as u32).to_le_bytes())?;
    w.write_all(bytes)
}
fn read_u32(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}
fn read_u64(r: &mut impl Read) -> io::Result<u64> {
    let mut b = [0; 8];
    r.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}
fn read_bytes(r: &mut impl Read) -> io::Result<Vec<u8>> {
    let len = read_u32(r)? as usize;
    if len > 64 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            crate::tr!("слишком длинное имя"),
        ));
    }
    let mut b = vec![0; len];
    r.read_exact(&mut b)?;
    Ok(b)
}

/// What changed on disk in one folder, read without holding the tree lock.
pub enum Patch {
    Keep,
    /// The folder is gone.
    Remove(u32),
    /// Re-read everything below (FSEvents could not say what changed inside).
    Replace(u32, Scanned),
    /// New direct contents; new subfolders already walked, vanished ones named.
    Update {
        node: u32,
        own: u64,
        big: Vec<BigFile>,
        added: Vec<Scanned>,
        removed: Vec<Box<str>>,
    },
}

/// Folders FSEvents reported, reduced to the nodes to re-read: a recursive
/// re-read of a folder covers everything below it.
pub fn targets(
    tree: &Tree,
    changed: &[(PathBuf, bool)],
    skip: &HashSet<PathBuf>,
) -> Vec<(u32, bool)> {
    let mut out: HashMap<u32, bool> = HashMap::new();
    for (path, recursive) in changed {
        if skip.iter().any(|s| path.starts_with(s)) {
            continue;
        }
        let Some((node, exact)) = tree.locate(path) else {
            continue;
        };
        // A folder the tree has never seen: its parent's listing brings it in.
        let recursive = *recursive && exact;
        let entry = out.entry(node).or_insert(false);
        *entry |= recursive;
    }
    let recursive: HashSet<u32> = out.iter().filter(|(_, &r)| r).map(|(&n, _)| n).collect();
    out.into_iter()
        .filter(|&(node, _)| {
            // Skip nodes already covered by a recursive re-read above them.
            let mut i = tree.nodes[node as usize].parent;
            while i < DEAD {
                if recursive.contains(&i) {
                    return false;
                }
                i = tree.nodes[i as usize].parent;
            }
            true
        })
        .collect()
}

/// Read one target from disk; runs in parallel with the tree only read-locked
/// for the existing child names.
pub fn read_patch(
    walker: &Walker,
    path: &Path,
    node: u32,
    recursive: bool,
    existing: &[Box<str>],
) -> Patch {
    if recursive {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into())
            .unwrap_or_default();
        if fs::symlink_metadata(path).is_err() {
            return Patch::Remove(node);
        }
        return Patch::Replace(node, walker.walk(path, name, 0));
    }
    match walker.list(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Patch::Remove(node),
        Err(_) => {
            // Unreadable now (permissions): keep what the tree knew.
            walker.errors.fetch_add(1, Ordering::Relaxed);
            Patch::Keep
        }
        Ok(listing) => {
            let current: HashSet<&str> = listing.subdirs.iter().map(|(n, _)| &**n).collect();
            let known: HashSet<&str> = existing.iter().map(|n| &**n).collect();
            let removed = existing
                .iter()
                .filter(|n| !current.contains(&***n))
                .cloned()
                .collect();
            let added = listing
                .subdirs
                .par_iter()
                .filter(|(n, _)| !known.contains(&**n))
                .map(|(n, p)| walker.walk(p, n.clone(), 1))
                .collect();
            Patch::Update {
                node,
                own: listing.own,
                big: listing.big,
                added,
                removed,
            }
        }
    }
}

impl Tree {
    pub fn apply(&mut self, patches: Vec<Patch>) {
        for patch in patches {
            match patch {
                Patch::Keep => {}
                Patch::Remove(node) => {
                    if node != 0 && self.alive(node) {
                        self.detach(node);
                    }
                }
                Patch::Replace(node, scanned) => {
                    if !self.alive(node) {
                        continue;
                    }
                    if node == 0 {
                        let root = std::mem::take(&mut self.root);
                        *self = Tree::from_scan(
                            root,
                            scanned,
                            self.event_id,
                            self.journal,
                            self.finished_at,
                        );
                        continue;
                    }
                    let parent = self.nodes[node as usize].parent;
                    self.detach(node);
                    self.graft(parent, scanned);
                }
                Patch::Update {
                    node,
                    own,
                    big,
                    added,
                    removed,
                } => {
                    if !self.alive(node) {
                        continue;
                    }
                    self.nodes[node as usize].own = own;
                    if big.is_empty() {
                        self.big.remove(&node);
                    } else {
                        self.big.insert(node, big);
                    }
                    for name in removed {
                        if let Some(child) = self.child(node, &name) {
                            self.detach(child);
                        }
                    }
                    for scanned in added {
                        if let Some(old) = self.child(node, &scanned.name) {
                            self.detach(old);
                        }
                        self.graft(node, scanned);
                    }
                }
            }
        }
        self.recompute();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(root: &Path) -> Tree {
        let skip = HashSet::new();
        let cancel = AtomicBool::new(false);
        let walker = Walker::new(root, &skip, &cancel).unwrap();
        let scanned = walker.walk(root, "".into(), 0);
        Tree::from_scan(root.to_path_buf(), scanned, 7, None, 1)
    }

    fn patch(tree: &mut Tree, dirs: &[(PathBuf, bool)]) {
        let skip = HashSet::new();
        let cancel = AtomicBool::new(false);
        let root = tree.root.clone();
        let walker = Walker::new(&root, &skip, &cancel).unwrap();
        let patches = targets(tree, dirs, &skip)
            .into_iter()
            .map(|(node, recursive)| {
                let names: Vec<Box<str>> = tree.nodes[node as usize]
                    .children
                    .iter()
                    .map(|&c| tree.nodes[c as usize].name.clone())
                    .collect();
                read_patch(&walker, &tree.path_of(node), node, recursive, &names)
            })
            .collect();
        tree.apply(patches);
    }

    fn fill(path: &Path, bytes: usize) {
        fs::write(path, vec![7u8; bytes]).unwrap();
    }

    #[test]
    fn incremental_update_matches_a_fresh_scan() {
        let root = std::env::temp_dir().join(format!("tm-tree-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::create_dir_all(root.join("gone/inner")).unwrap();
        fill(&root.join("a/b/big.bin"), 11 * 1024 * 1024);
        fill(&root.join("gone/inner/x"), 50_000);
        fill(&root.join("top.txt"), 10_000);
        let mut tree = scan(&root);

        // Change the disk: new folder, removed folder, grown file.
        fs::create_dir_all(root.join("a/new/deep")).unwrap();
        fill(&root.join("a/new/deep/y"), 70_000);
        fs::remove_dir_all(root.join("gone")).unwrap();
        fill(&root.join("top.txt"), 200_000);
        patch(
            &mut tree,
            &[
                (root.join("a"), false),
                (root.clone(), false),
                (root.join("gone/inner"), false),
            ],
        );
        let fresh = scan(&root);
        assert_eq!(tree.nodes[0].total, fresh.nodes[0].total);
        assert!(tree.find(&root.join("a/new/deep")).is_some());
        assert!(tree.find(&root.join("gone")).is_none());

        // Round trip through the file keeps totals and big files.
        let file = root.with_extension("bin");
        tree.save(&file).unwrap();
        let loaded = Tree::load(&file).unwrap();
        assert_eq!(loaded.nodes[0].total, fresh.nodes[0].total);
        assert_eq!(loaded.live_nodes(), fresh.live_nodes());
        assert_eq!(loaded.event_id, 7);
        let dir = loaded.find(&root.join("a/b")).unwrap();
        assert_eq!(&*loaded.big[&dir][0].name, "big.bin");

        // Recursive re-read of a subtree.
        fs::remove_dir_all(root.join("a/new")).unwrap();
        let mut loaded = loaded;
        patch(
            &mut loaded,
            &[(root.join("a"), true), (root.join("a/b"), false)],
        );
        assert_eq!(loaded.nodes[0].total, scan(&root).nodes[0].total);

        // Forgetting a deleted file and folder.
        let before = loaded.nodes[0].total;
        let big = loaded.big[&loaded.find(&root.join("a/b")).unwrap()][0].size;
        loaded.forget(&root.join("a/b/big.bin"), big);
        assert_eq!(loaded.nodes[0].total, before - big);
        loaded.forget(&root.join("a"), 0);
        assert!(loaded.find(&root.join("a")).is_none());

        fs::remove_dir_all(&root).unwrap();
        fs::remove_file(&file).unwrap();
    }
}
