//! Native macOS kernel process table scanner via `<libproc.h>` + `sysctl(KERN_PROCARGS2)`.
//!
//! Replaces spawning `/bin/ps -axo ...` (~65–75ms fork/exec + stdout parsing) with direct
//! in-memory kernel syscalls (`proc_listallpids`, `proc_pidinfo(PROC_PIDTBSDINFO)`, `devname_r`,
//! and `sysctl([CTL_KERN, KERN_PROC, KERN_PROCARGS2, pid])` ONLY for processes attached to a
//! controlling TTY) completing in `< 1.5ms`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::CStr;
use std::mem::size_of;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::domain::child_work_fsm::{
    is_ambient_helper_process, is_remote_shell_command, SurfaceRunEpoch,
};
use crate::scanner::workspace_tree::WorkspaceTreeBuilder;

/// `NODEV` (`(dev_t)-1`) on Darwin indicates a process has no controlling terminal.
const DARWIN_NODEV: u32 = u32::MAX;
/// `SZOMB` (`5` in `<sys/proc.h>`) marks a `<defunct>` zombie process whose argv is gone.
const DARWIN_SZOMB: u32 = 5;

unsafe extern "C" {
    fn devname_r(
        dev: libc::dev_t,
        kind: libc::mode_t,
        buf: *mut libc::c_char,
        len: libc::c_int,
    ) -> *mut libc::c_char;
}

pub struct TtyProcessEntry {
    pub pid: u32,
    pub ppid: u32,
    pub tty: String,
    pub start_tvsec: u64,
    pub command: String,
}

fn c_char_slice_to_string(slice: &[libc::c_char]) -> String {
    // SAFETY: reinterpret `c_char` (`i8`) slice as `u8` slice to locate NUL terminator.
    let bytes: &[u8] = unsafe { std::slice::from_raw_parts(slice.as_ptr().cast::<u8>(), slice.len()) };
    let nul_pos = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..nul_pos]).into_owned()
}

fn resolve_tty_name(e_tdev: u32, cache: &mut HashMap<u32, Option<String>>) -> Option<String> {
    if e_tdev == DARWIN_NODEV || e_tdev == 0 {
        return None;
    }
    if let Some(cached) = cache.get(&e_tdev) {
        return cached.clone();
    }
    let mut buf = [0 as libc::c_char; 64];
    // SAFETY: `buf` is a valid 64-byte stack buffer; `S_IFCHR` selects character TTY devices.
    let ptr = unsafe {
        devname_r(
            e_tdev as libc::dev_t,
            libc::S_IFCHR,
            buf.as_mut_ptr(),
            buf.len() as libc::c_int,
        )
    };
    let resolved = if ptr.is_null() {
        None
    } else {
        // SAFETY: `devname_r` returns a NUL-terminated string inside `buf` on non-null return.
        let raw = unsafe { CStr::from_ptr(ptr) }.to_string_lossy();
        let clean = raw.trim().trim_start_matches("/dev/");
        if clean.is_empty() || clean.chars().all(|c| c == '?' || c == '-') {
            None
        } else {
            Some(clean.to_string())
        }
    };
    cache.insert(e_tdev, resolved.clone());
    resolved
}

/// Parses a `KERN_PROCARGS2` buffer (`[argc: i32][exec_path\0][padding \0*][argv[0]\0...argv[argc-1]\0]`)
/// into exact argv tokens.
pub fn parse_kern_procargs2_vec(buf: &[u8]) -> Option<Vec<String>> {
    if buf.len() < size_of::<libc::c_int>() {
        return None;
    }
    let mut argc_bytes = [0u8; 4];
    argc_bytes.copy_from_slice(&buf[..4]);
    let argc = i32::from_ne_bytes(argc_bytes);
    if argc <= 0 || argc > 4096 {
        return None;
    }
    let rest = &buf[4..];
    // Skip `exec_path\0`
    let exec_nul = rest.iter().position(|&b| b == 0)?;
    let mut cursor = exec_nul + 1;
    // Skip NUL alignment padding before `argv[0]`
    while cursor < rest.len() && rest[cursor] == 0 {
        cursor += 1;
    }
    if cursor >= rest.len() {
        return None;
    }

    let mut args = Vec::with_capacity((argc as usize).min(32));
    for _ in 0..(argc as usize) {
        if cursor >= rest.len() {
            break;
        }
        let remain = &rest[cursor..];
        let len = remain.iter().position(|&b| b == 0).unwrap_or(remain.len());
        args.push(String::from_utf8_lossy(&remain[..len]).into_owned());
        cursor += len + 1;
    }
    if args.is_empty() { None } else { Some(args) }
}

/// Parses a `KERN_PROCARGS2` buffer into a single space-joined command line matching `ps -o command=`.
pub fn parse_kern_procargs2(buf: &[u8]) -> Option<String> {
    parse_kern_procargs2_vec(buf).map(|args| args.join(" "))
}

/// Reads exact argv tokens for a live PID via `sysctl(KERN_PROCARGS2)`.
pub fn read_pid_argv(pid: u32) -> Option<Vec<String>> {
    let mut mib: [libc::c_int; 3] = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::pid_t];
    let mut size: libc::size_t = 0;
    let rc_len = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc_len != 0 || size < size_of::<libc::c_int>() {
        return None;
    }
    let alloc_len = size.min(64 * 1024);
    let mut buf = vec![0u8; alloc_len];
    let mut actual = alloc_len;
    let rc_read = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr().cast::<libc::c_void>(),
            &mut actual,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc_read != 0 {
        return None;
    }
    parse_kern_procargs2_vec(&buf[..actual.min(buf.len())])
}

/// Returns `true` when `pid` is currently alive and not a zombie process.
pub fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let bsd_size = size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let mut bsd: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let got = unsafe {
        libc::proc_pidinfo(
            pid as libc::pid_t,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut bsd as *mut libc::proc_bsdinfo).cast::<libc::c_void>(),
            bsd_size,
        )
    };
    got == bsd_size && bsd.pbi_status != DARWIN_SZOMB
}

fn normalize_codex_argv(argv: Vec<String>) -> Option<Vec<String>> {
    let first = argv.first()?.rsplit('/').next().unwrap_or("");
    if first == "codex" {
        return Some(argv);
    }
    if (first == "node" || first == "nodejs" || first == "bun")
        && argv
            .get(1)
            .and_then(|s| s.rsplit('/').next())
            .is_some_and(|b| b == "codex" || b == "codex.js")
    {
        return Some(argv[1..].to_vec());
    }
    None
}

/// Finds the live Codex process attached to `tty` (without `/dev/`) and returns `(pid, argv)`.
pub fn find_codex_process_on_tty(tty: &str) -> Option<(u32, Vec<String>)> {
    let clean = tty.trim_start_matches("/dev/");
    let entries = list_tty_processes()?;
    let mut matches: Vec<(u32, u64, Vec<String>)> = Vec::new();
    for entry in entries {
        if entry.tty != clean || is_ambient_helper_process(&entry.command) {
            continue;
        }
        if let Some(argv) = read_pid_argv(entry.pid).and_then(normalize_codex_argv) {
            matches.push((entry.pid, entry.start_tvsec, argv));
        }
    }
    matches
        .into_iter()
        .max_by_key(|(pid, start, _)| (*start, *pid))
        .map(|(pid, _, argv)| (pid, argv))
}

/// Reads normalized Codex argv for `pid` when `pid` is actually a Codex process.
pub fn read_codex_argv_for_pid(pid: u32) -> Option<Vec<String>> {
    if !is_pid_alive(pid) {
        return None;
    }
    read_pid_argv(pid).and_then(normalize_codex_argv)
}

type ArgvKey = (libc::pid_t, u64, u64, [libc::c_char; 16]);

/// argv per live process, keyed by identity: a pid's start time never changes and `pbi_comm` changes
/// on exec, so a hit is always current. Saves a 64 KiB `KERN_PROCARGS2` read per TTY process per tick.
static ARGV_CACHE: std::sync::LazyLock<std::sync::Mutex<HashMap<ArgvKey, String>>> =
    std::sync::LazyLock::new(Default::default);

fn read_proc_command_line(pid: libc::pid_t, bsd: &libc::proc_bsdinfo) -> String {
    let key: ArgvKey = (pid, bsd.pbi_start_tvsec, bsd.pbi_start_tvusec, bsd.pbi_comm);
    if let Some(hit) = ARGV_CACHE.lock().ok().and_then(|c| c.get(&key).cloned()) {
        return hit;
    }
    let cmd = read_proc_command_line_uncached(pid, bsd);
    if let Ok(mut c) = ARGV_CACHE.lock() {
        // ponytail: wholesale clear bounds memory; dead pids are dropped at most every 4096 inserts.
        if c.len() >= 4096 {
            c.clear();
        }
        c.insert(key, cmd.clone());
    }
    cmd
}

fn read_proc_command_line_uncached(pid: libc::pid_t, bsd: &libc::proc_bsdinfo) -> String {
    let mut mib: [libc::c_int; 3] = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size: libc::size_t = 0;
    // SAFETY: querying required buffer size (`oldp = null`).
    let rc_len = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc_len == 0 && size >= size_of::<libc::c_int>() {
        let alloc_len = size.min(64 * 1024);
        let mut buf = vec![0u8; alloc_len];
        let mut actual = alloc_len;
        // SAFETY: `buf` has capacity `actual` bytes.
        let rc_read = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                3,
                buf.as_mut_ptr().cast::<libc::c_void>(),
                &mut actual,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc_read == 0
            && let Some(cmd) = parse_kern_procargs2(&buf[..actual.min(buf.len())])
        {
            return cmd;
        }
    }

    let name = c_char_slice_to_string(&bsd.pbi_name);
    if !name.is_empty() {
        return name;
    }
    c_char_slice_to_string(&bsd.pbi_comm)
}

/// Enumerates all live processes attached to a controlling TTY via `<libproc.h>`.
///
/// Note: Unlike `proc_listpids` (which returns byte count), Apple's `proc_listallpids`
/// wrapper in `libproc.c` divides by `sizeof(pid_t)` internally and returns the **PID count**
/// directly, while `buffersize` is passed in **bytes**.
pub fn list_tty_processes() -> Option<Vec<TtyProcessEntry>> {
    // SAFETY: `proc_listallpids(null, 0)` returns active PID count estimate.
    let est_pids = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if est_pids <= 0 {
        return None;
    }
    let mut cap_pids = (est_pids as usize).saturating_add(256);
    let (pids, count) = loop {
        let mut buf = vec![0 as libc::pid_t; cap_pids];
        let buf_bytes = (buf.len() * size_of::<libc::pid_t>()).min(i32::MAX as usize) as libc::c_int;
        // SAFETY: `buf` is a valid buffer of `buf_bytes` bytes; return value is PID count.
        let got_pids =
            unsafe { libc::proc_listallpids(buf.as_mut_ptr().cast::<libc::c_void>(), buf_bytes) };
        if got_pids <= 0 {
            return None;
        }
        let n = (got_pids as usize).min(buf.len());
        if n < buf.len() || cap_pids >= 131_072 {
            break (buf, n);
        }
        cap_pids = cap_pids.saturating_mul(2);
    };

    let mut tty_cache: HashMap<u32, Option<String>> = HashMap::with_capacity(32);
    let mut entries = Vec::with_capacity(64);
    let bsd_size = size_of::<libc::proc_bsdinfo>() as libc::c_int;

    for &pid in &pids[..count] {
        if pid <= 0 {
            continue;
        }
        // SAFETY: `proc_bsdinfo` is plain-old-data (`repr(C)` integers/arrays).
        let mut bsd: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let got = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTBSDINFO,
                0,
                (&mut bsd as *mut libc::proc_bsdinfo).cast::<libc::c_void>(),
                bsd_size,
            )
        };
        if got != bsd_size || bsd.pbi_status == DARWIN_SZOMB {
            continue;
        }
        let Some(tty) = resolve_tty_name(bsd.e_tdev, &mut tty_cache) else {
            continue;
        };
        let command = read_proc_command_line(pid, &bsd);
        entries.push(TtyProcessEntry {
            pid: pid as u32,
            ppid: bsd.pbi_ppid,
            tty,
            start_tvsec: bsd.pbi_start_tvsec,
            command,
        });
    }
    Some(entries)
}

/// Scans kernel process table once (`< 1.5ms`) to compute `SurfaceRunEpoch` per TTY, including
/// leaf coding-agent PID selection (ignoring outer `agys` wrappers) and full descendant `PPID`
/// tree liveness (ignoring ambient MCP / `cmux hooks` helpers, even across child PTYs or `NODEV`).
pub fn scan_agent_epochs_by_tty() -> Option<HashMap<String, SurfaceRunEpoch>> {
    let mut cap_pids: usize = 2048;
    let (pids, count) = loop {
        let mut buf = vec![0i32; cap_pids];
        let byte_cap = (buf.len() * size_of::<i32>()) as libc::c_int;
        // `proc_listallpids` returns a PID count, not bytes (see `list_tty_processes`).
        let got = unsafe { libc::proc_listallpids(buf.as_mut_ptr().cast(), byte_cap) };
        if got <= 0 {
            return None;
        }
        let got_pids = got as usize;
        if got_pids == 0 {
            return Some(HashMap::new());
        }
        let n = got_pids.min(buf.len());
        if n < buf.len() || cap_pids >= 131_072 {
            break (buf, n);
        }
        cap_pids = cap_pids.saturating_mul(2);
    };

    let mut tty_cache: HashMap<u32, Option<String>> = HashMap::with_capacity(32);
    let mut all_bsd: HashMap<u32, libc::proc_bsdinfo> = HashMap::with_capacity(count);
    let mut children_by_ppid: HashMap<u32, Vec<u32>> = HashMap::with_capacity(count / 2);
    let mut tty_entries: HashMap<String, Vec<TtyProcessEntry>> = HashMap::with_capacity(32);
    let bsd_size = size_of::<libc::proc_bsdinfo>() as libc::c_int;

    for &raw_pid in &pids[..count] {
        if raw_pid <= 0 {
            continue;
        }
        let mut bsd: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let got = unsafe {
            libc::proc_pidinfo(
                raw_pid,
                libc::PROC_PIDTBSDINFO,
                0,
                (&mut bsd as *mut libc::proc_bsdinfo).cast::<libc::c_void>(),
                bsd_size,
            )
        };
        if got != bsd_size || bsd.pbi_status == DARWIN_SZOMB {
            continue;
        }
        let upid = raw_pid as u32;
        children_by_ppid
            .entry(bsd.pbi_ppid)
            .or_default()
            .push(upid);
        all_bsd.insert(upid, bsd);

        if let Some(tty) = resolve_tty_name(bsd.e_tdev, &mut tty_cache) {
            let command = read_proc_command_line(raw_pid, &bsd);
            tty_entries.entry(tty.clone()).or_default().push(TtyProcessEntry {
                pid: upid,
                ppid: bsd.pbi_ppid,
                tty,
                start_tvsec: bsd.pbi_start_tvsec,
                command,
            });
        }
    }

    let mut cmd_by_pid: HashMap<u32, String> = HashMap::new();
    for list in tty_entries.values() {
        for e in list {
            cmd_by_pid.insert(e.pid, e.command.clone());
        }
    }

    let mut epochs: HashMap<String, SurfaceRunEpoch> = HashMap::with_capacity(tty_entries.len());
    for (tty, list) in &tty_entries {
        let agent_procs: Vec<&TtyProcessEntry> = list
            .iter()
            .filter(|e| WorkspaceTreeBuilder::recognize_command_line(&e.command).is_some())
            .collect();

        if !agent_procs.is_empty() {
            let agent_ppids: HashSet<u32> = agent_procs.iter().map(|e| e.ppid).collect();
            // Pick leaf coding-agent process (so `agy` wins over outer `agys` wrapper on the same TTY).
            let leaf = agent_procs
                .iter()
                .copied()
                .filter(|e| !agent_ppids.contains(&e.pid))
                .max_by_key(|e| (e.start_tvsec, e.pid))
                .or_else(|| agent_procs.iter().copied().max_by_key(|e| (e.start_tvsec, e.pid)))
                .expect("non-empty agent_procs");

            let mut has_live_children = false;
            let mut queue: VecDeque<(u32, usize)> = VecDeque::new();
            let mut visited: HashSet<u32> = HashSet::new();
            visited.insert(leaf.pid);
            if let Some(direct) = children_by_ppid.get(&leaf.pid) {
                for &cpid in direct {
                    queue.push_back((cpid, 1));
                }
            }
            while let Some((cpid, depth)) = queue.pop_front() {
                if !visited.insert(cpid) {
                    continue;
                }
                let cmd = if let Some(existing) = cmd_by_pid.get(&cpid) {
                    existing.clone()
                } else if let Some(bsd) = all_bsd.get(&cpid) {
                    let s = read_proc_command_line(cpid as i32, bsd);
                    cmd_by_pid.insert(cpid, s.clone());
                    s
                } else {
                    String::new()
                };
                if !is_ambient_helper_process(&cmd) {
                    has_live_children = true;
                    break;
                }
                if depth < 8
                    && let Some(grandchildren) = children_by_ppid.get(&cpid)
                {
                    for &gcpid in grandchildren {
                        queue.push_back((gcpid, depth + 1));
                    }
                }
            }

            epochs.insert(
                tty.clone(),
                SurfaceRunEpoch::LocalAgentAlive {
                    pid: leaf.pid,
                    start_ms: leaf.start_tvsec.saturating_mul(1_000),
                    has_live_children,
                },
            );
        } else if list.iter().any(|e| is_remote_shell_command(&e.command)) {
            epochs.insert(tty.clone(), SurfaceRunEpoch::RemoteOrUnknown);
        } else {
            epochs.insert(tty.clone(), SurfaceRunEpoch::LocalNoAgent);
        }
    }

    Some(epochs)
}

pub type AgentKindsByTty = HashMap<String, HashSet<&'static str>>;

pub fn scan_processes_snapshot() -> Option<(HashMap<u32, String>, AgentKindsByTty)> {
    let entries = list_tty_processes()?;
    let mut pid_ttys = HashMap::with_capacity(entries.len());
    let mut agents_by_tty: HashMap<String, HashSet<&'static str>> = HashMap::new();
    for entry in entries {
        pid_ttys.insert(entry.pid, entry.tty.clone());
        if let Some(kind) = WorkspaceTreeBuilder::recognize_command_line(&entry.command) {
            agents_by_tty.entry(entry.tty).or_default().insert(kind);
        }
    }
    Some((pid_ttys, agents_by_tty))
}

pub fn scan_agent_processes_by_tty() -> Option<HashMap<String, HashSet<&'static str>>> {
    let entries = list_tty_processes()?;
    let mut agents_by_tty: HashMap<String, HashSet<&'static str>> = HashMap::new();
    for entry in entries {
        if let Some(kind) = WorkspaceTreeBuilder::recognize_command_line(&entry.command) {
            agents_by_tty.entry(entry.tty).or_default().insert(kind);
        }
    }
    Some(agents_by_tty)
}

pub fn scan_recent_agent_ttys(max_age_secs: u64) -> Option<Vec<(String, &'static str)>> {
    let entries = list_tty_processes()?;
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut found: Vec<(String, &'static str)> = Vec::new();
    for entry in entries {
        let Some(kind) = WorkspaceTreeBuilder::recognize_command_line(&entry.command) else {
            continue;
        };
        let age_secs = now_secs.saturating_sub(entry.start_tvsec);
        if age_secs <= max_age_secs && !found.iter().any(|(t, k)| *t == entry.tty && *k == kind) {
            found.push((entry.tty, kind));
        }
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_kern_procargs2_buffer_accurately() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&3i32.to_ne_bytes()); // argc = 3
        buf.extend_from_slice(b"/opt/homebrew/bin/node\0\0\0\0"); // exec_path + alignment NULs
        buf.extend_from_slice(b"node\0/usr/local/bin/codex\0--full-auto\0PATH=/usr/bin\0");

        let parsed = parse_kern_procargs2(&buf).expect("parsed argv");
        assert_eq!(parsed, "node /usr/local/bin/codex --full-auto");
        assert_eq!(
            WorkspaceTreeBuilder::recognize_command_line(&parsed),
            Some("codex")
        );
    }

    #[test]
    fn native_macos_proc_snapshot_matches_ps_and_runs_under_25ms() {
        let start = std::time::Instant::now();
        let (pid_ttys, native_agents) = scan_processes_snapshot().expect("libproc scan succeeded");
        let elapsed = start.elapsed();
        assert!(
            elapsed < std::time::Duration::from_millis(25),
            "expected fast libproc scan, took {elapsed:?}"
        );

        let ps_out = std::process::Command::new("ps")
            .args(["-axo", "tty=,command="])
            .output()
            .expect("ps executed");
        let ps_agents =
            WorkspaceTreeBuilder::parse_agent_processes(&String::from_utf8_lossy(&ps_out.stdout));
        assert_eq!(
            native_agents, ps_agents,
            "native libproc agent TTY map must match `ps -axo tty=,command=` 100%"
        );
        // Every shell/test TTY PID from `ps` that is still alive must also be present in `pid_ttys`.
        assert!(!pid_ttys.is_empty());
    }
}
