//! File operations for Seeker: copying with progress, moving, the Trash
//! (freedesktop.org spec), aliases, new folders, volumes and ejecting.

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub fn trash_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| platinum::theme::home().join(".local/share"));
    base.join("Trash")
}

pub fn trash_files() -> PathBuf {
    trash_dir().join("files")
}

pub fn trash_count() -> usize {
    fs::read_dir(trash_files()).map(|rd| rd.count()).unwrap_or(0)
}

/// A name that doesn't exist yet in `dir`: "name", "name 2", … with the
/// extension kept.
pub fn unique_in(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() && fs::symlink_metadata(&p).is_err() {
        return p;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    for n in 2.. {
        let cand = dir.join(format!("{stem} {n}{ext}"));
        if !cand.exists() && fs::symlink_metadata(&cand).is_err() {
            return cand;
        }
    }
    unreachable!()
}

fn copy_name(dir: &Path, name: &str, suffix: &str) -> PathBuf {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    let first = dir.join(format!("{stem} {suffix}{ext}"));
    if fs::symlink_metadata(&first).is_err() {
        return first;
    }
    for n in 2.. {
        let cand = dir.join(format!("{stem} {suffix} {n}{ext}"));
        if fs::symlink_metadata(&cand).is_err() {
            return cand;
        }
    }
    unreachable!()
}

pub fn new_folder(dir: &Path) -> io::Result<PathBuf> {
    let p = unique_in(dir, "untitled folder");
    fs::create_dir(&p)?;
    Ok(p)
}

pub fn make_alias(p: &Path) -> io::Result<PathBuf> {
    let dir = p.parent().unwrap_or(Path::new("/"));
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let target = copy_name(dir, &name, "alias");
    std::os::unix::fs::symlink(p, &target)?;
    Ok(target)
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() + 0 && i + 2 <= b.len() - 1 {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn now_iso() -> String {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        libc::localtime_r(&t, &mut tm);
    }
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
}

/// Move a file or folder to the Trash.
pub fn trash(p: &Path) -> io::Result<()> {
    let files = trash_files();
    let info = trash_dir().join("info");
    fs::create_dir_all(&files)?;
    fs::create_dir_all(&info)?;
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "item".into());
    let dest = unique_in(&files, &name);
    let dest_name = dest.file_name().unwrap().to_string_lossy().to_string();
    let abs = fs::canonicalize(p.parent().unwrap_or(Path::new("/"))).unwrap_or_default().join(p.file_name().unwrap_or_default());
    fs::write(info.join(format!("{dest_name}.trashinfo")), format!("[Trash Info]\nPath={}\nDeletionDate={}\n", percent_encode(&abs.to_string_lossy()), now_iso()))?;
    match fs::rename(p, &dest) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
            copy_tree(p, &dest, &mut |_| true)?;
            remove_tree(p)
        }
        Err(e) => {
            let _ = fs::remove_file(info.join(format!("{dest_name}.trashinfo")));
            Err(e)
        }
    }
}

/// Where a trashed item came from.
pub fn trash_origin(name: &str) -> Option<PathBuf> {
    let text = fs::read_to_string(trash_dir().join("info").join(format!("{name}.trashinfo"))).ok()?;
    text.lines().find_map(|l| l.strip_prefix("Path=")).map(|p| PathBuf::from(percent_decode(p)))
}

/// Put a trashed item back where it was.
pub fn put_away(name: &str) -> io::Result<PathBuf> {
    let origin = trash_origin(name).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "original location unknown"))?;
    let dir = origin.parent().unwrap_or(Path::new("/")).to_path_buf();
    fs::create_dir_all(&dir)?;
    let dest = unique_in(&dir, &origin.file_name().unwrap_or_default().to_string_lossy());
    fs::rename(trash_files().join(name), &dest)?;
    let _ = fs::remove_file(trash_dir().join("info").join(format!("{name}.trashinfo")));
    Ok(dest)
}

pub fn empty_trash() -> io::Result<()> {
    for sub in ["files", "info"] {
        if let Ok(rd) = fs::read_dir(trash_dir().join(sub)) {
            for e in rd.flatten() {
                let _ = remove_tree(&e.path());
            }
        }
    }
    Ok(())
}

pub fn remove_tree(p: &Path) -> io::Result<()> {
    let md = fs::symlink_metadata(p)?;
    if md.is_dir() {
        // Make read-only folders deletable.
        let _ = fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(md.mode() | 0o700));
        fs::remove_dir_all(p)
    } else {
        fs::remove_file(p)
    }
}

/// Copy a file or folder tree; `progress(bytes)` returns false to stop.
pub fn copy_tree(src: &Path, dst: &Path, progress: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
    let md = fs::symlink_metadata(src)?;
    if md.file_type().is_symlink() {
        let t = fs::read_link(src)?;
        std::os::unix::fs::symlink(t, dst)?;
        return Ok(());
    }
    if md.is_dir() {
        fs::create_dir_all(dst)?;
        for e in fs::read_dir(src)? {
            let e = e?;
            copy_tree(&e.path(), &dst.join(e.file_name()), progress)?;
        }
        let _ = fs::set_permissions(dst, md.permissions());
        return Ok(());
    }
    use std::io::{Read, Write};
    let mut r = fs::File::open(src)?;
    let mut w = fs::File::create(dst)?;
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        w.write_all(&buf[..n])?;
        if !progress(n as u64) {
            drop(w);
            let _ = fs::remove_file(dst);
            return Err(io::Error::new(io::ErrorKind::Interrupted, "stopped"));
        }
    }
    let _ = fs::set_permissions(dst, md.permissions());
    Ok(())
}

/// Bytes in a tree (for progress and Get Info).
pub fn tree_size(p: &Path, stop: &AtomicBool) -> (u64, u64) {
    let Ok(md) = fs::symlink_metadata(p) else { return (0, 0) };
    if !md.is_dir() {
        return (md.len(), 1);
    }
    let mut total = (0, 0);
    if let Ok(rd) = fs::read_dir(p) {
        for e in rd.flatten() {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let (b, n) = tree_size(&e.path(), stop);
            total.0 += b;
            total.1 += n;
        }
    }
    total
}

pub fn same_device(a: &Path, b: &Path) -> bool {
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev(),
        _ => false,
    }
}

#[derive(Default)]
pub struct Progress {
    pub total: u64,
    pub done: u64,
    pub current: String,
    pub items_left: usize,
    pub finished: bool,
    pub error: Option<String>,
    pub stop: bool,
    pub verb: String,
}

/// Copy or move items into `dest` on a background thread.
pub fn start_transfer(items: Vec<PathBuf>, dest: PathBuf, mv: bool) -> Arc<Mutex<Progress>> {
    let p = Arc::new(Mutex::new(Progress { verb: if mv { "Moving".into() } else { "Copying".into() }, items_left: items.len(), ..Default::default() }));
    let pc = p.clone();
    std::thread::spawn(move || {
        let stop = AtomicBool::new(false);
        let total: u64 = items.iter().map(|i| tree_size(i, &stop).0).sum();
        pc.lock().unwrap().total = total.max(1);
        for (k, src) in items.iter().enumerate() {
            let name = src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            {
                let mut g = pc.lock().unwrap();
                g.current = name.clone();
                g.items_left = items.len() - k;
            }
            let target = if src.parent() == Some(dest.as_path()) && !mv { copy_name(&dest, &name, "copy") } else { unique_in(&dest, &name) };
            let res = if mv {
                match fs::rename(src, &target) {
                    Ok(()) => Ok(()),
                    Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
                        let mut cb = |n: u64| {
                            let mut g = pc.lock().unwrap();
                            g.done += n;
                            !g.stop
                        };
                        copy_tree(src, &target, &mut cb).and_then(|_| remove_tree(src))
                    }
                    Err(e) => Err(e),
                }
            } else {
                let mut cb = |n: u64| {
                    let mut g = pc.lock().unwrap();
                    g.done += n;
                    !g.stop
                };
                copy_tree(src, &target, &mut cb)
            };
            if let Err(e) = res {
                let mut g = pc.lock().unwrap();
                if e.kind() != io::ErrorKind::Interrupted {
                    g.error = Some(format!("“{name}” could not be {}: {e}", if mv { "moved" } else { "copied" }));
                }
                break;
            }
        }
        pc.lock().unwrap().finished = true;
    });
    p
}

pub fn duplicate(p: &Path) -> io::Result<PathBuf> {
    let dir = p.parent().unwrap_or(Path::new("/"));
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let target = copy_name(dir, &name, "copy");
    copy_tree(p, &target, &mut |_| true)?;
    Ok(target)
}

// ---- volumes -----------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    pub name: String,
    pub mount: PathBuf,
    pub device: String,
    pub removable: bool,
    pub optical: bool,
    /// False: a plugged-in disk not mounted yet (`mount` is empty).
    pub mounted: bool,
}

fn unescape_mount(s: &str) -> String {
    s.replace("\\040", " ").replace("\\011", "\t").replace("\\012", "\n").replace("\\134", "\\")
}

pub fn volumes() -> Vec<Volume> {
    let s = platinum::Settings::load();
    let mut v = vec![Volume { name: s.str_or("disk-name", "NeoOS HD").to_string(), mount: PathBuf::from("/"), device: String::new(), removable: false, optical: false, mounted: true }];
    let user = std::env::var("USER").unwrap_or_default();
    let text = fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 3 {
            continue;
        }
        let mp = unescape_mount(f[1]);
        let dev = f[0];
        let interesting = mp.starts_with("/run/media/") || mp.starts_with("/media/") || (mp.starts_with("/mnt/") && mp.matches('/').count() == 2);
        if !interesting || mp == format!("/run/media/{user}") || mp == format!("/media/{user}") {
            continue;
        }
        if v.iter().any(|x| x.mount == Path::new(&mp)) {
            continue;
        }
        let name = Path::new(&mp).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(mp.clone());
        v.push(Volume { name, mount: PathBuf::from(&mp), device: dev.to_string(), removable: true, optical: dev.contains("/sr") || f[2] == "iso9660" || f[2] == "udf", mounted: true });
    }
    // Plugged-in disks that aren't mounted: shown greyed until opened.
    for d in unmounted_disks() {
        if !v.iter().any(|x| x.device == d.device) {
            v.push(d);
        }
    }
    v
}

/// Removable and hot-plugged partitions with a filesystem but no mount point.
fn unmounted_disks() -> Vec<Volume> {
    let Ok(o) = std::process::Command::new("lsblk").args(["-P", "-b", "-o", "PATH,LABEL,MOUNTPOINT,RM,HOTPLUG,TYPE,FSTYPE,SIZE"]).output() else { return vec![] };
    let mut out = vec![];
    for line in String::from_utf8_lossy(&o.stdout).lines() {
        let f = parse_pairs(line);
        let get = |k: &str| f.iter().find(|(a, _)| a == k).map(|(_, b)| b.as_str()).unwrap_or("");
        let fs = get("FSTYPE");
        let external = get("RM") == "1" || get("HOTPLUG") == "1";
        let skip_fs = fs.is_empty() || fs == "swap" || fs == "crypto_LUKS" || fs.ends_with("_member");
        if !external || skip_fs || !get("MOUNTPOINT").is_empty() || !matches!(get("TYPE"), "part" | "disk" | "rom") {
            continue;
        }
        let size: u64 = get("SIZE").parse().unwrap_or(0);
        let name = if get("LABEL").is_empty() { format!("{} Volume", neoui::xdg::format_size(size)) } else { get("LABEL").to_string() };
        let dev = get("PATH").to_string();
        out.push(Volume { name, mount: PathBuf::new(), optical: get("TYPE") == "rom" || dev.contains("/sr"), device: dev, removable: true, mounted: false });
    }
    out
}

/// `KEY="value" KEY="value"` (lsblk -P), with \xNN escapes.
fn parse_pairs(line: &str) -> Vec<(String, String)> {
    let mut v = vec![];
    let mut rest = line.trim();
    while let Some(eq) = rest.find("=\"") {
        let key = rest[..eq].trim().to_string();
        let after = &rest[eq + 2..];
        let Some(end) = after.find('"') else { break };
        let raw = &after[..end];
        let mut val = String::new();
        let b = raw.as_bytes();
        let mut bytes = vec![];
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'\\' && i + 3 < b.len() && b[i + 1] == b'x' {
                if let Ok(n) = u8::from_str_radix(&raw[i + 2..i + 4], 16) {
                    bytes.push(n);
                    i += 4;
                    continue;
                }
            }
            bytes.push(b[i]);
            i += 1;
        }
        val.push_str(&String::from_utf8_lossy(&bytes));
        v.push((key, val));
        rest = &after[end + 1..];
    }
    v
}

/// Mount a plugged-in disk (no password for removable disks with udisks).
/// Returns where it was mounted.
pub fn mount(v: &Volume) -> Result<PathBuf, String> {
    if neoui::xdg::which("udisksctl").is_some() {
        let o = std::process::Command::new("udisksctl").args(["mount", "--no-user-interaction", "-b", &v.device]).output().map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&o.stdout).to_string();
        if o.status.success() {
            // "Mounted /dev/sdb1 at /run/media/me/LABEL"
            if let Some(i) = text.find(" at ") {
                return Ok(PathBuf::from(text[i + 4..].trim().trim_end_matches('.')));
            }
        } else {
            let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
            if !err.contains("AlreadyMounted") {
                return Err(err);
            }
        }
    } else if neoui::xdg::which("gio").is_some() {
        let o = std::process::Command::new("gio").args(["mount", "-d", &v.device]).output().map_err(|e| e.to_string())?;
        if !o.status.success() {
            return Err(String::from_utf8_lossy(&o.stderr).trim().to_string());
        }
    } else {
        return Err("Neither udisksctl (udisks2) nor gio is installed, so disks can't be mounted without the terminal.".into());
    }
    // Find where it went.
    volumes().into_iter().find(|x| x.device == v.device && x.mounted).map(|x| x.mount).ok_or_else(|| "The disk was mounted, but NeoOS couldn't find where.".into())
}

/// (free, total) bytes on the filesystem holding `p`.
pub fn disk_space(p: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    Some((st.f_bavail as u64 * st.f_frsize as u64, st.f_blocks as u64 * st.f_frsize as u64))
}

pub fn eject(v: &Volume) -> Result<(), String> {
    let run = |args: &[&str]| -> Result<(), String> {
        let o = std::process::Command::new(args[0]).args(&args[1..]).output().map_err(|e| e.to_string())?;
        if o.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
        }
    };
    let mp = v.mount.to_string_lossy().to_string();
    if !v.mounted {
        // Not mounted: just power it off so it can be unplugged.
        return run(&["udisksctl", "power-off", "--no-user-interaction", "-b", &v.device]);
    }
    if neoui::xdg::which("udisksctl").is_some() && v.device.starts_with("/dev/") {
        // Unmount only: the disk stays on the desktop, greyed, until it's
        // unplugged (Eject it again then to power it off).
        run(&["udisksctl", "unmount", "-b", &v.device])?;
        if v.optical {
            let _ = run(&["eject", &v.device]);
        }
        return Ok(());
    }
    if neoui::xdg::which("gio").is_some() {
        if run(&["gio", "mount", "-u", &mp]).is_ok() {
            return Ok(());
        }
    }
    run(&["umount", &mp])
}

/// rwx string for a mode.
pub fn mode_string(mode: u32, dir: bool) -> String {
    let mut s = String::from(if dir { "d" } else { "-" });
    for shift in [6, 3, 0] {
        let m = (mode >> shift) & 7;
        s.push(if m & 4 != 0 { 'r' } else { '-' });
        s.push(if m & 2 != 0 { 'w' } else { '-' });
        s.push(if m & 1 != 0 { 'x' } else { '-' });
    }
    s
}
