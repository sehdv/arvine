//! Bounded in-memory file cache shared by the runner's built-ins.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

/// Timestamps tick coarsely (up to ~16 ms), so a file changed this recently can change
/// again without any of them moving.
const RACY: Duration = Duration::from_millis(50);

/// File contents keyed by path, served only while mtime, length and change time still match.
pub struct RamCache {
    cap: usize,
    ttl: Duration,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    entries: HashMap<PathBuf, Entry>,
    used: usize,
    tick: u64,
}

struct Entry {
    stamp: Stamp,
    /// The stamp was too fresh to trust: compare bytes before serving.
    racy: bool,
    data: Arc<[u8]>,
    tick: u64,
    touched: Instant,
}

/// Modified time, length, change time. Unlike the first, the last cannot be set back.
type Stamp = (SystemTime, u64, SystemTime);

fn is_racy(stamp: Stamp) -> bool {
    // A change time in the future counts as recent.
    !matches!(stamp.2.elapsed(), Ok(age) if age >= RACY)
}

#[cfg(unix)]
fn change_time(_: &Path, meta: &fs::Metadata) -> io::Result<SystemTime> {
    use std::os::unix::fs::MetadataExt;
    // Times before 1970 all map to the epoch.
    let seconds = u64::try_from(meta.ctime()).unwrap_or(0);
    Ok(SystemTime::UNIX_EPOCH + Duration::new(seconds, meta.ctime_nsec() as u32))
}

#[cfg(windows)]
fn change_time(path: &Path, _: &fs::Metadata) -> io::Result<SystemTime> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, GetFileInformationByHandleEx, FILE_BASIC_INFO,
    };
    /// 100 ns ticks from 1601 to 1970.
    const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;

    let file = fs::File::open(path)?;
    let mut info = FILE_BASIC_INFO::default();
    // SAFETY: the handle is open for the whole call and the buffer matches the class and size.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileBasicInfo,
            std::ptr::from_mut(&mut info).cast(),
            std::mem::size_of::<FILE_BASIC_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let ticks = u64::try_from(info.ChangeTime - UNIX_EPOCH_TICKS).unwrap_or(0);
    let since = Duration::new(ticks / 10_000_000, (ticks % 10_000_000) as u32 * 100);
    Ok(SystemTime::UNIX_EPOCH + since)
}

impl State {
    fn remove(&mut self, path: &Path) {
        if let Some(entry) = self.entries.remove(path) {
            self.used -= entry.data.len();
        }
    }

    fn expire(&mut self, ttl: Duration) {
        let used = &mut self.used;
        self.entries.retain(|_, entry| {
            let live = entry.touched.elapsed() < ttl;
            if !live {
                *used -= entry.data.len();
            }
            live
        });
    }

    fn evict_to(&mut self, limit: usize) {
        while self.used > limit {
            let oldest = self.entries.iter().min_by_key(|(_, e)| e.tick);
            let Some(path) = oldest.map(|(path, _)| path.clone()) else {
                break;
            };
            self.remove(&path);
        }
    }
}

impl RamCache {
    /// `cap_bytes` bounds the content bytes held; entries idle for `ttl` are dropped.
    pub fn new(cap_bytes: usize, ttl: Duration) -> Self {
        Self {
            cap: cap_bytes,
            ttl,
            state: Mutex::default(),
        }
    }

    /// Returns the file's bytes, from memory when unchanged on disk.
    /// Files larger than the cap are read every time and never stored.
    pub fn read(&self, path: &Path) -> io::Result<Arc<[u8]>> {
        let meta = fs::metadata(path)?;
        let stamp = (meta.modified()?, meta.len(), change_time(path, &meta)?);
        {
            let mut state = self.lock();
            state.expire(self.ttl);
            state.tick += 1;
            let tick = state.tick;
            if let Some(entry) = state.entries.get_mut(path) {
                if entry.stamp == stamp && (!entry.racy || *entry.data == *fs::read(path)?) {
                    entry.racy = is_racy(stamp);
                    entry.tick = tick;
                    entry.touched = Instant::now();
                    return Ok(entry.data.clone());
                }
                state.remove(path);
            }
        }
        // Read outside the lock so a slow disk does not stall other readers.
        let data: Arc<[u8]> = fs::read(path)?.into();
        if data.len() <= self.cap {
            let mut state = self.lock();
            state.remove(path);
            state.evict_to(self.cap - data.len());
            state.used += data.len();
            state.tick += 1;
            let entry = Entry {
                stamp,
                racy: is_racy(stamp),
                data: data.clone(),
                tick: state.tick,
                touched: Instant::now(),
            };
            state.entries.insert(path.to_path_buf(), entry);
        }
        Ok(data)
    }

    /// Content bytes currently held.
    pub fn bytes_used(&self) -> usize {
        self.lock().used
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;

    const LONG: Duration = Duration::from_secs(3600);

    fn file(dir: &tempfile::TempDir, name: &str, content: &[u8]) -> PathBuf {
        let path = dir.path().join(name);
        fs::write(&path, content).expect("write");
        path
    }

    fn read(cache: &RamCache, path: &Path) -> Arc<[u8]> {
        cache.read(path).expect("read")
    }

    fn cached(cache: &RamCache, path: &Path) -> bool {
        cache.lock().entries.contains_key(path)
    }

    fn set_mtime(path: &Path, time: SystemTime) {
        let file = File::options().write(true).open(path).expect("open");
        file.set_modified(time).expect("set mtime");
    }

    #[test]
    fn warm_read_shares_the_same_bytes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let a = file(&dir, "a", b"hello");
        let cache = RamCache::new(100, LONG);
        let first = read(&cache, &a);
        assert_eq!(&*first, b"hello");
        assert!(Arc::ptr_eq(&first, &read(&cache, &a)));
        assert_eq!(cache.bytes_used(), 5);
    }

    #[test]
    fn evicts_the_least_recently_used_first() {
        let dir = tempfile::tempdir().expect("tempdir");
        let [a, b, c, d] = ["a", "b", "c", "d"].map(|n| file(&dir, n, &[0; 4]));
        let cache = RamCache::new(12, LONG);
        for path in [&a, &b, &c, &a, &d] {
            read(&cache, path);
        }
        assert!(!cached(&cache, &b));
        assert!([&a, &c, &d].iter().all(|p| cached(&cache, p)));
    }

    #[test]
    fn never_exceeds_the_cap() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cache = RamCache::new(10, LONG);
        for (i, len) in [3, 7, 1, 10, 0, 6, 5, 9].into_iter().enumerate() {
            read(&cache, &file(&dir, &i.to_string(), &vec![0; len]));
            assert!(cache.bytes_used() <= 10);
        }
    }

    #[test]
    fn file_larger_than_the_cap_is_returned_uncached() {
        let dir = tempfile::tempdir().expect("tempdir");
        let small = file(&dir, "small", b"ab");
        let big = file(&dir, "big", &[7; 11]);
        let cache = RamCache::new(10, LONG);
        read(&cache, &small);
        assert_eq!(read(&cache, &big).len(), 11);
        assert!(!cached(&cache, &big));
        assert!(cached(&cache, &small));
    }

    #[test]
    fn length_change_invalidates_even_with_the_same_mtime() {
        let dir = tempfile::tempdir().expect("tempdir");
        let a = file(&dir, "a", b"one");
        set_mtime(&a, SystemTime::UNIX_EPOCH + LONG);
        let cache = RamCache::new(100, LONG);
        read(&cache, &a);
        fs::write(&a, b"three").expect("write");
        set_mtime(&a, SystemTime::UNIX_EPOCH + LONG);
        assert_eq!(&*read(&cache, &a), b"three");
        assert_eq!(cache.bytes_used(), 5);
    }

    #[test]
    fn mtime_change_invalidates_even_with_the_same_length() {
        let dir = tempfile::tempdir().expect("tempdir");
        let a = file(&dir, "a", b"one");
        set_mtime(&a, SystemTime::UNIX_EPOCH + LONG);
        let cache = RamCache::new(100, LONG);
        read(&cache, &a);
        fs::write(&a, b"two").expect("write");
        set_mtime(&a, SystemTime::UNIX_EPOCH + LONG * 2);
        assert_eq!(&*read(&cache, &a), b"two");
        assert_eq!(cache.bytes_used(), 3);
    }

    #[test]
    fn idle_entries_expire() {
        let dir = tempfile::tempdir().expect("tempdir");
        let a = file(&dir, "a", b"aaaa");
        let b = file(&dir, "b", b"bb");
        let cache = RamCache::new(100, Duration::from_millis(50));
        read(&cache, &a);
        std::thread::sleep(Duration::from_millis(80));
        read(&cache, &b);
        assert!(!cached(&cache, &a));
        assert_eq!(cache.bytes_used(), 2);
    }

    #[test]
    fn missing_file_is_an_error_even_if_it_was_cached() {
        let dir = tempfile::tempdir().expect("tempdir");
        let a = file(&dir, "a", b"x");
        let cache = RamCache::new(100, LONG);
        read(&cache, &a);
        fs::remove_file(&a).expect("remove");
        assert!(cache.read(&a).is_err());
    }

    #[test]
    fn concurrent_readers_keep_the_accounting_exact() {
        let dir = tempfile::tempdir().expect("tempdir");
        let paths: Vec<_> = (0..8)
            .map(|i| file(&dir, &i.to_string(), &[0; 4]))
            .collect();
        let cache = RamCache::new(16, LONG);
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    paths
                        .iter()
                        .cycle()
                        .take(200)
                        .for_each(|p| drop(read(&cache, p)))
                });
            }
        });
        let held: usize = cache.lock().entries.values().map(|e| e.data.len()).sum();
        assert_eq!(cache.bytes_used(), held);
        assert!(held <= 16);
    }
}
