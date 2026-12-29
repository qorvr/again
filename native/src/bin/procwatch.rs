// again-procwatch — tiny kernel process watcher for Again
//
// Subscribes to Linux kernel process start/exit events (via Netlink `cn_proc`)
// instead of polling `/proc`. While nothing is starting or exiting it sits
// completely asleep with 0% CPU and 0 syscalls, then wakes up the instant a
// process launches or closes and notifies Again over its local Unix socket.
//
// Flags:
//   --uid <id>       Only watch processes owned by this user ID (default: current user)
//   --socket <path>  Unix socket to send JSON events to (default: $XDG_RUNTIME_DIR/again.sock)
//   --stdout         Print events to stdout instead of sending them to a socket
//
// Needs CAP_NET_ADMIN to bind the kernel connector socket (e.g. via `setcap` or systemd).

#[cfg(target_os = "linux")]
mod linux_procwatch {
use std::collections::HashSet;
use std::ffi::c_void;
use std::fs;
use std::io::Write;
use std::mem::size_of;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const AF_NETLINK: i32 = 16;
const SOCK_DGRAM: i32 = 2;
const SOCK_CLOEXEC: i32 = 0o2000000;
const NETLINK_CONNECTOR: i32 = 11;
const CN_IDX_PROC: u32 = 1;
const CN_VAL_PROC: u32 = 1;
const PROC_CN_MCAST_LISTEN: u32 = 1;
const PROC_CN_MCAST_IGNORE: u32 = 2;
const NLMSG_DONE: u16 = 3;

const PROC_EVENT_EXEC: u32 = 0x0000_0002;
const PROC_EVENT_EXIT: u32 = 0x8000_0000;

unsafe extern "C" {
    fn socket(domain: i32, ty: i32, protocol: i32) -> i32;
    fn bind(fd: i32, addr: *const SockaddrNl, addrlen: u32) -> i32;
    fn send(fd: i32, buf: *const c_void, len: usize, flags: i32) -> isize;
    fn recv(fd: i32, buf: *mut c_void, len: usize, flags: i32) -> isize;
    fn close(fd: i32) -> i32;
    fn getpid() -> u32;
    fn getuid() -> u32;
}

#[repr(C)]
struct SockaddrNl {
    nl_family: u16,
    nl_pad: u16,
    nl_pid: u32,
    nl_groups: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NlMsgHdr {
    nlmsg_len: u32,
    nlmsg_type: u16,
    nlmsg_flags: u16,
    nlmsg_seq: u32,
    nlmsg_pid: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CbId {
    idx: u32,
    val: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CnMsg {
    id: CbId,
    seq: u32,
    ack: u32,
    len: u16,
    flags: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CnProcCtrlMsg {
    nl_hdr: NlMsgHdr,
    cn_msg: CnMsg,
    op: u32,
}

struct NlSocket(i32);

impl NlSocket {
    fn open_and_listen() -> Result<Self, String> {
        let fd = unsafe { socket(AF_NETLINK, SOCK_DGRAM | SOCK_CLOEXEC, NETLINK_CONNECTOR) };
        if fd < 0 {
            return Err("socket(AF_NETLINK, NETLINK_CONNECTOR) failed".to_string());
        }
        let addr = SockaddrNl {
            nl_family: AF_NETLINK as u16,
            nl_pad: 0,
            nl_pid: unsafe { getpid() },
            nl_groups: CN_IDX_PROC,
        };
        let rc = unsafe { bind(fd, &addr, size_of::<SockaddrNl>() as u32) };
        if rc < 0 {
            unsafe { close(fd) };
            return Err("bind(CN_IDX_PROC) failed (requires CAP_NET_ADMIN)".to_string());
        }
        let s = Self(fd);
        s.set_mcast(PROC_CN_MCAST_LISTEN)?;
        Ok(s)
    }

    fn set_mcast(&self, op: u32) -> Result<(), String> {
        let msg = CnProcCtrlMsg {
            nl_hdr: NlMsgHdr {
                nlmsg_len: size_of::<CnProcCtrlMsg>() as u32,
                nlmsg_type: NLMSG_DONE,
                nlmsg_flags: 0,
                nlmsg_seq: 0,
                nlmsg_pid: unsafe { getpid() },
            },
            cn_msg: CnMsg {
                id: CbId {
                    idx: CN_IDX_PROC,
                    val: CN_VAL_PROC,
                },
                seq: 0,
                ack: 0,
                len: size_of::<u32>() as u16,
                flags: 0,
            },
            op,
        };
        let n = unsafe { send(self.0, &msg as *const _ as *const c_void, size_of::<CnProcCtrlMsg>(), 0) };
        if n < 0 {
            return Err("send(PROC_CN_MCAST) failed".to_string());
        }
        Ok(())
    }
}

impl Drop for NlSocket {
    fn drop(&mut self) {
        let _ = self.set_mcast(PROC_CN_MCAST_IGNORE);
        unsafe {
            close(self.0);
        }
    }
}

fn read_u32(buf: &[u8], off: usize) -> Option<u32> {
    let slice: [u8; 4] = buf.get(off..off + 4)?.try_into().ok()?;
    Some(u32::from_ne_bytes(slice))
}

fn emit_socket(sock_path: &PathBuf, json: &str) {
    if let Ok(mut stream) = UnixStream::connect(sock_path) {
        let _ = stream.write_all(json.as_bytes());
    }
}

pub fn main() {
    let mut target_uid: u32 = unsafe { getuid() };
    let mut sock_path = std::env::var_os("XDG_RUNTIME_DIR")
        .map(|d| PathBuf::from(d).join("again.sock"))
        .unwrap_or_else(|| PathBuf::from(format!("/tmp/again-{target_uid}.sock")));
    let mut use_stdout = false;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--uid" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<u32>().ok()) {
                    target_uid = v;
                    i += 1;
                }
            }
            "--socket" => {
                if let Some(v) = args.get(i + 1) {
                    sock_path = PathBuf::from(v);
                    i += 1;
                }
            }
            "--stdout" => {
                use_stdout = true;
            }
            _ => {}
        }
        i += 1;
    }

    let nl = match NlSocket::open_and_listen() {
        Ok(s) => s,
        Err(err) => {
            eprintln!("again-procwatch: {err}");
            std::process::exit(1);
        }
    };

    let emit = |msg: String| {
        if use_stdout {
            println!("{msg}");
        } else {
            emit_socket(&sock_path, &msg);
        }
    };

    emit("{\"event\":\"proc_hello\"}".to_string());
    let mut tracked_pids: HashSet<u32> = HashSet::new();
    // Seed currently running target-UID PIDs once at startup (zero polling afterwards).
    if let Ok(entries) = fs::read_dir("/proc") {
        for entry in entries.flatten() {
            if let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>()
                && let Ok(meta) = fs::metadata(entry.path())
                && meta.uid() == target_uid
            {
                tracked_pids.insert(pid);
            }
        }
    }
    let mut buf = [0u8; 4096];
    let mut last_hello = Instant::now();

    loop {
        let n = unsafe { recv(nl.0, buf.as_mut_ptr() as *mut c_void, buf.len(), 0) };
        if n <= 0 {
            continue;
        }
        let packet = &buf[..n as usize];
        let hdr_size = size_of::<NlMsgHdr>();
        let cn_size = size_of::<CnMsg>();
        if packet.len() < hdr_size + cn_size + 16 {
            continue;
        }
        let nl_type = u16::from_ne_bytes([packet[4], packet[5]]);
        if nl_type != NLMSG_DONE {
            continue;
        }

        // Kernel struct proc_event starts right after nlmsghdr + cn_msg:
        // offset 0: what (u32)
        // offset 4: cpu (u32)
        // offset 8: timestamp_ns (u64)
        // offset 16: event_data { process_pid (i32), process_tgid (i32), ... }
        let ev_off = hdr_size + cn_size;
        let Some(what) = read_u32(packet, ev_off) else {
            continue;
        };
        let Some(pid) = read_u32(packet, ev_off + 16) else {
            continue;
        };
        let Some(tgid) = read_u32(packet, ev_off + 20) else {
            continue;
        };
        // Only track thread-group leaders (actual processes, not threads)
        if pid == 0 || pid != tgid {
            continue;
        }

        if last_hello.elapsed() >= Duration::from_secs(30) {
            emit("{\"event\":\"proc_hello\"}".to_string());
            last_hello = Instant::now();
        }

        match what {
            PROC_EVENT_EXEC => {
                let proc_dir = format!("/proc/{pid}");
                if let Ok(meta) = fs::metadata(proc_dir)
                    && meta.uid() == target_uid
                {
                    tracked_pids.insert(pid);
                    emit(format!("{{\"event\":\"proc_open\",\"pid\":{pid}}}"));
                }
            }
            PROC_EVENT_EXIT => {
                if tracked_pids.remove(&pid) {
                    emit(format!("{{\"event\":\"proc_exit\",\"pid\":{pid}}}"));
                }
            }
            _ => {}
        }
    }
}
}

#[cfg(target_os = "linux")]
fn main() {
    linux_procwatch::main();
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("again-procwatch is Linux-only (Windows and macOS track closes natively inside again-native).");
}
