//! Cross-platform read-only host environment probes and runtime identity.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    net::SocketAddr,
    path::Path,
    sync::{OnceLock, RwLock},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

pub const APP_NAME: &str = "QuickAgent";

pub const TOOLS: &[&str] = &[
    "sys_disk_space",
    "sys_which",
    "sys_listening_ports",
    "sys_processes",
    "sys_host_status",
];
pub fn is_tool(name: &str) -> bool { TOOLS.contains(&name) }
pub fn execute(name: &str, args: &Value) -> Result<Value> {
    match name {
        "sys_disk_space" => disk_space(args),
        "sys_which" => which(args),
        "sys_listening_ports" => listening_ports(args),
        "sys_processes" => processes(args),
        "sys_host_status" => host_status(args),
        _ => anyhow::bail!("unknown sys probe: {name}"),
    }
}

#[derive(Clone, Debug, Default)]
struct RuntimeIdentityState {
    listen_addr: Option<SocketAddr>,
    mcp_listen_addr: Option<SocketAddr>,
    isolated: bool,
    launch_mode: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct RuntimeIdentitySnapshot {
    pub app_name: &'static str,
    pub package_name: &'static str,
    pub version: &'static str,
    pub pid: u32,
    pub listen_addr: Option<String>,
    pub port: Option<u16>,
    pub base_url: Option<String>,
    pub agent_url: Option<String>,
    pub mcp_listen_addr: Option<String>,
    pub mcp_port: Option<u16>,
    pub isolated: bool,
    pub launch_mode: Option<String>,
    pub started_at_ms: u64,
    pub uptime_secs: u64,
}

static PROCESS_STARTED_AT: OnceLock<(Instant, u64)> = OnceLock::new();
static RUNTIME_IDENTITY: OnceLock<RwLock<RuntimeIdentityState>> = OnceLock::new();

fn process_start() -> &'static (Instant, u64) {
    PROCESS_STARTED_AT.get_or_init(|| {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        (Instant::now(), now_ms)
    })
}

fn identity_lock() -> &'static RwLock<RuntimeIdentityState> {
    RUNTIME_IDENTITY.get_or_init(|| RwLock::new(RuntimeIdentityState::default()))
}

pub(crate) fn mark_process_started() {
    let _ = process_start();
}

pub(crate) fn set_launch_mode(mode: &str, isolated: bool) {
    mark_process_started();
    if let Ok(mut guard) = identity_lock().write() {
        guard.launch_mode = Some(mode.to_owned());
        guard.isolated = isolated;
    }
}

pub(crate) fn set_listen_addr(addr: SocketAddr) {
    mark_process_started();
    if let Ok(mut guard) = identity_lock().write() {
        guard.listen_addr = Some(addr);
    }
}

pub(crate) fn set_mcp_listen_addr(addr: SocketAddr) {
    mark_process_started();
    if let Ok(mut guard) = identity_lock().write() {
        guard.mcp_listen_addr = Some(addr);
    }
}

pub(crate) fn format_urls_for_addr(addr: SocketAddr) -> (String, String) {
    let host = match addr.ip() {
        std::net::IpAddr::V4(ip) if ip.is_unspecified() => "127.0.0.1".to_owned(),
        std::net::IpAddr::V4(ip) => ip.to_string(),
        std::net::IpAddr::V6(ip) if ip.is_unspecified() => "[::1]".to_owned(),
        std::net::IpAddr::V6(ip) => format!("[{ip}]"),
    };
    let base_url = format!("http://{host}:{}", addr.port());
    let agent_url = format!("{base_url}/agent/");
    (base_url, agent_url)
}

pub(crate) fn runtime_identity() -> RuntimeIdentitySnapshot {
    let (started_instant, started_at_ms) = *process_start();
    let state = identity_lock()
        .read()
        .map(|g| g.clone())
        .unwrap_or_default();
    let (base_url, agent_url) = state
        .listen_addr
        .map(format_urls_for_addr)
        .map(|(b, a)| (Some(b), Some(a)))
        .unwrap_or((None, None));
    RuntimeIdentitySnapshot {
        app_name: APP_NAME,
        package_name: env!("CARGO_PKG_NAME"),
        version: env!("CARGO_PKG_VERSION"),
        pid: std::process::id(),
        listen_addr: state.listen_addr.map(|a| a.to_string()),
        port: state.listen_addr.map(|a| a.port()),
        base_url,
        agent_url,
        mcp_listen_addr: state.mcp_listen_addr.map(|a| a.to_string()),
        mcp_port: state.mcp_listen_addr.map(|a| a.port()),
        isolated: state.isolated,
        launch_mode: state.launch_mode,
        started_at_ms,
        uptime_secs: started_instant.elapsed().as_secs(),
    }
}

fn disk_space(args: &Value) -> Result<Value> {
    let path = Path::new(args["path"].as_str().or(args["workspace_root"].as_str()).unwrap_or(".")).canonicalize()?;
    #[cfg(unix)]
    let (total, available, free) = {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let raw=CString::new(path.as_os_str().as_bytes()).context("path contains NUL")?;
        let mut v:libc::statvfs=unsafe{std::mem::zeroed()};
        ensure!(unsafe{libc::statvfs(raw.as_ptr(),&mut v)}==0,"statvfs failed: {}",std::io::Error::last_os_error());
        let unit=if v.f_frsize==0{v.f_bsize as u64}else{v.f_frsize as u64};
        (v.f_blocks as u64*unit,v.f_bavail as u64*unit,v.f_bfree as u64*unit)
    };
    #[cfg(windows)]
    let (total, available, free) = {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let wide:Vec<u16>=path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let(mut a,mut t,mut f)=(0u64,0u64,0u64);
        ensure!(unsafe{GetDiskFreeSpaceExW(wide.as_ptr(),&mut a,&mut t,&mut f)}!=0,"GetDiskFreeSpaceExW failed: {}",std::io::Error::last_os_error()); (t,a,f)
    };
    #[cfg(not(any(unix,windows)))]
    let (total,available,free):(u64,u64,u64)=anyhow::bail!("disk query unsupported");
    let used=if total==0{0.0}else{(total.saturating_sub(free) as f64/total as f64*100.0).clamp(0.0,100.0)};
    let display_path = crate::tools::file_edit::display_path(&path);
    Ok(json!({"path":display_path,"total_bytes":total,"available_bytes":available,"free_bytes":free,"available_gb":available as f64/1_000_000_000.0,"used_percent":used}))
}
fn which(args:&Value)->Result<Value>{
    let names=args["names"].as_array().context("names must be an array")?;ensure!(names.len()<=32,"sys.which accepts at most 32 names");
    let mut dirs=std::env::var_os("PATH").map(|v|std::env::split_paths(&v).collect::<Vec<_>>()).unwrap_or_default();
    for extra in crate::tools::shell_environment::existing_standard_toolchain_dirs() {
        if !dirs.contains(&extra) {
            dirs.push(extra);
        }
    }
    #[cfg(windows)] let exts:Vec<String>=std::env::var("PATHEXT").unwrap_or_else(|_|".COM;.EXE;.BAT;.CMD".into()).split(';').map(str::to_ascii_lowercase).collect();
    #[cfg(not(windows))] let exts:Vec<String>=vec![String::new()];
    let mut found=BTreeMap::new();
    for item in names { let n=item.as_str().context("command name must be a string")?;ensure!(!n.is_empty()&&!n.contains('/')&&!n.contains('\\')&&!n.contains('\0'),"sys.which expects bare names");
        let candidates=if Path::new(n).extension().is_some(){vec![n.to_owned()]}else{exts.iter().map(|e|if e.is_empty(){n.to_owned()}else{format!("{n}{e}")}).collect()};
        let path=dirs.iter().flat_map(|d|candidates.iter().map(move|c|d.join(c))).find(|p|p.is_file()&&executable(p)).and_then(|p|p.canonicalize().ok()).map(|p|crate::tools::file_edit::display_path(&p));found.insert(n.to_owned(),path);
    } Ok(json!({"found":found}))
}
#[cfg(unix)] fn executable(p:&Path)->bool{use std::os::unix::fs::PermissionsExt;std::fs::metadata(p).is_ok_and(|m|m.permissions().mode()&0o111!=0)}
#[cfg(windows)] fn executable(_p:&Path)->bool{true}

#[cfg(target_os="linux")]
fn listening_ports(args:&Value)->Result<Value>{
    let wanted=args["port"].as_u64().map(|v|v as u16);ensure!(args["port"].is_null()||args["port"].as_u64().is_some_and(|v|v<=65535),"port must be 0..65535");let local=args["loopback_only"]==true;let mut out=Vec::new();
    for(file,proto)in[("/proc/net/tcp","tcp"),("/proc/net/tcp6","tcp6")]{let text=match std::fs::read_to_string(file){Ok(v)=>v,Err(e)if e.kind()==std::io::ErrorKind::NotFound=>continue,Err(e)=>return Err(e.into())};for line in text.lines().skip(1){let c:Vec<_>=line.split_whitespace().collect();if c.get(3)!=Some(&"0A"){continue;}let Some((addr,hex))=c.get(1).and_then(|v|v.rsplit_once(':'))else{continue};let Ok(port)=u16::from_str_radix(hex,16)else{continue};if wanted.is_some_and(|v|v!=port){continue;}let ip=if proto=="tcp"{u32::from_str_radix(addr,16).ok().map(|v|std::net::Ipv4Addr::from(v.to_ne_bytes()).to_string())}else{decode_v6(addr)};let Some(ip)=ip else{continue};if local&&!ip.parse::<std::net::IpAddr>().is_ok_and(|v|v.is_loopback()){continue;}out.push(json!({"protocol":proto,"address":ip,"port":port}));}}
    out.sort_by_key(|v|(v["port"].as_u64(),v["protocol"].as_str().map(str::to_owned),v["address"].as_str().map(str::to_owned)));Ok(json!({"ports":out,"supported":true}))
}
#[cfg(target_os="linux")] fn decode_v6(raw:&str)->Option<String>{if raw.len()!=32{return None;}let mut b=[0u8;16];for(i,w)in raw.as_bytes().chunks_exact(8).enumerate(){b[i*4..i*4+4].copy_from_slice(&u32::from_str_radix(std::str::from_utf8(w).ok()?,16).ok()?.to_ne_bytes());}Some(std::net::Ipv6Addr::from(b).to_string())}
#[cfg(windows)]
fn listening_ports(args:&Value)->Result<Value>{
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetExtendedTcpTable,MIB_TCPROW_OWNER_PID,MIB_TCP6ROW_OWNER_PID,TCP_TABLE_OWNER_PID_LISTENER};use windows_sys::Win32::Networking::WinSock::{AF_INET,AF_INET6};
    let wanted=args["port"].as_u64().map(|v|v as u16);ensure!(args["port"].is_null()||args["port"].as_u64().is_some_and(|v|v<=65535),"port must be 0..65535");let local=args["loopback_only"]==true;let mut out=Vec::new();
    unsafe fn get(f:u32)->Result<Vec<u8>>{let mut n=0u32;let _=unsafe{GetExtendedTcpTable(std::ptr::null_mut(),&mut n,0,f,TCP_TABLE_OWNER_PID_LISTENER,0)};let mut b=vec![0u8;n as usize];let r=unsafe{GetExtendedTcpTable(b.as_mut_ptr().cast(),&mut n,0,f,TCP_TABLE_OWNER_PID_LISTENER,0)};ensure!(r==0,"GetExtendedTcpTable failed: {r}");Ok(b)}
    for(f,proto)in[(AF_INET as u32,"tcp"),(AF_INET6 as u32,"tcp6")]{let b=unsafe{get(f)}?;if b.len()<4{continue;}let n=u32::from_ne_bytes(b[..4].try_into()?)as usize;if f==AF_INET as u32{let rows=unsafe{std::slice::from_raw_parts(b.as_ptr().add(4).cast::<MIB_TCPROW_OWNER_PID>(),n.min(8192))};for r in rows{let port=u16::from_be(r.dwLocalPort as u16);let ip=std::net::Ipv4Addr::from(u32::from_be(r.dwLocalAddr)).to_string();if wanted.is_some_and(|p|p!=port)||local&&!ip.parse::<std::net::IpAddr>().is_ok_and(|v|v.is_loopback()){continue;}out.push(json!({"protocol":proto,"address":ip,"port":port,"pid":r.dwOwningPid}));}}else{let rows=unsafe{std::slice::from_raw_parts(b.as_ptr().add(4).cast::<MIB_TCP6ROW_OWNER_PID>(),n.min(8192))};for r in rows{let port=u16::from_be(r.dwLocalPort as u16);let ip=std::net::Ipv6Addr::from(r.ucLocalAddr).to_string();if wanted.is_some_and(|p|p!=port)||local&&!ip.parse::<std::net::IpAddr>().is_ok_and(|v|v.is_loopback()){continue;}out.push(json!({"protocol":proto,"address":ip,"port":port,"pid":r.dwOwningPid}));}}}Ok(json!({"ports":out,"supported":true}))
}
#[cfg(target_os="macos")]
fn listening_ports(args:&Value)->Result<Value>{
    let wanted=args["port"].as_u64().map(|v|v as u16);ensure!(args["port"].is_null()||args["port"].as_u64().is_some_and(|v|v<=65535),"port must be 0..65535");let local=args["loopback_only"]==true;
    let output=std::process::Command::new("/usr/sbin/lsof").args(["-nP","-iTCP","-sTCP:LISTEN","-F","pcn"]).output();
    let Ok(output)=output else { return Ok(json!({"ports":[],"supported":false})); };
    if !output.status.success() && !output.stdout.is_empty() { anyhow::bail!("lsof failed"); }
    let text=String::from_utf8_lossy(&output.stdout);
    let mut out=Vec::new();
    let mut pid:Option<u32>=None;
    let mut proc_name:Option<String>=None;
    for line in text.lines() {
        if let Some(v)=line.strip_prefix('p') { pid=v.parse().ok(); proc_name=None; }
        else if let Some(v)=line.strip_prefix('c') { proc_name=Some(v.to_owned()); }
        else if let Some(v)=line.strip_prefix('n') {
            let Some((raw_addr,raw_port))=v.rsplit_once(':') else { continue; };
            let Ok(port)=raw_port.parse::<u16>() else { continue; };
            if wanted.is_some_and(|p|p!=port) { continue; }
            let ip=raw_addr.trim_start_matches('[').trim_end_matches(']');
            let proto=if raw_addr.starts_with('[') || ip.contains(':') { "tcp6" } else { "tcp" };
            let addr=if ip=="*" { if proto=="tcp6" { "::" } else { "0.0.0.0" } } else { ip };
            if local && !addr.parse::<std::net::IpAddr>().is_ok_and(|a|a.is_loopback()) { continue; }
            let mut row=json!({"protocol":proto,"address":addr,"port":port});
            if let Some(p)=pid { row["pid"]=json!(p); }
            if let Some(ref c)=proc_name { row["process"]=json!(c); }
            out.push(row);
        }
    }
    out.sort_by_key(|v|(v["port"].as_u64(),v["protocol"].as_str().map(str::to_owned),v["address"].as_str().map(str::to_owned)));
    Ok(json!({"ports":out,"supported":true}))
}
#[cfg(not(any(target_os="linux",target_os="macos",windows)))] fn listening_ports(_:&Value)->Result<Value>{Ok(json!({"ports":[],"supported":false}))}

fn process_filter(args:&Value)->Result<String>{
    let filter=args["filter"].as_str().unwrap_or("");
    ensure!(filter.chars().count()<=256,"process filter exceeds 256 characters");
    Ok(filter.to_lowercase())
}

#[cfg(target_os="macos")]
#[link(name="proc")]
unsafe extern "C" {
    fn proc_listpids(kind:u32,type_info:u32,buffer:*mut std::ffi::c_void,buffersize:i32)->i32;
    fn proc_name(pid:i32,buffer:*mut std::ffi::c_void,buffersize:u32)->i32;
}
#[cfg(target_os="macos")]
fn processes(args:&Value)->Result<Value>{
    let needed=unsafe{proc_listpids(0,0,std::ptr::null_mut(),0)}.max(0) as usize;
    let mut pids=vec![0i32;(needed/4+16).min(32768)];
    let read=unsafe{proc_listpids(0,0,pids.as_mut_ptr().cast(),(pids.len()*4) as i32)}.max(0) as usize;
    let system_truncated=needed/4>pids.len() || read/4>pids.len();
    pids.truncate((read/4).min(pids.len()));
    let limit=args["limit"].as_u64().unwrap_or(200).clamp(1,1000) as usize;
    let filter=process_filter(args)?;
    let mut out=Vec::new();
    for pid in pids.into_iter().filter(|pid|*pid>0) {
        let mut name=[0i8;256];
        if unsafe{proc_name(pid,name.as_mut_ptr().cast(),name.len() as u32)}<=0 { continue; }
        let end=name.iter().position(|v|*v==0).unwrap_or(name.len());
        let name=String::from_utf8_lossy(unsafe{std::slice::from_raw_parts(name.as_ptr().cast::<u8>(),end)}).into_owned();
        if name.to_lowercase().contains(&filter) { out.push(json!({"pid":pid as u32,"name":name})); }
    }
    out.sort_by_key(|v|v["pid"].as_u64());
    let truncated=system_truncated || out.len()>limit;
    out.truncate(limit);
    Ok(json!({"processes":out,"truncated":truncated,"supported":true}))
}

#[cfg(target_os="linux")]
fn processes(args:&Value)->Result<Value>{
    let limit=args["limit"].as_u64().unwrap_or(200).clamp(1,1000) as usize;
    let filter=process_filter(args)?;
    let mut out=Vec::new();
    for entry in std::fs::read_dir("/proc")?.flatten() {
        let Some(pid)=entry.file_name().to_str().and_then(|value|value.parse::<u32>().ok()) else { continue; };
        let name=std::fs::read_to_string(entry.path().join("comm")).unwrap_or_default().trim().to_owned();
        if name.is_empty() || !name.to_lowercase().contains(&filter) { continue; }
        let stat=std::fs::read_to_string(entry.path().join("stat")).unwrap_or_default();
        let tail=stat.rsplit_once(')').map(|(_,value)|value.trim()).unwrap_or("");
        let fields:Vec<_>=tail.split_whitespace().collect();
        out.push(json!({"pid":pid,"ppid":fields.get(1).and_then(|value|value.parse::<u32>().ok()),"name":name,"state":fields.first()}));
    }
    out.sort_by_key(|value|value["pid"].as_u64());
    let truncated=out.len()>limit;
    out.truncate(limit);
    Ok(json!({"processes":out,"truncated":truncated,"supported":true}))
}

#[cfg(windows)]
fn processes(args:&Value)->Result<Value>{
    use std::os::windows::io::{AsRawHandle,FromRawHandle};
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    let limit=args["limit"].as_u64().unwrap_or(200).clamp(1,1000) as usize;
    let filter=process_filter(args)?;
    let raw=unsafe{CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS,0)};
    ensure!(raw!=INVALID_HANDLE_VALUE,"process snapshot failed");
    let handle=unsafe{std::os::windows::io::OwnedHandle::from_raw_handle(raw)};
    let mut entry:PROCESSENTRY32W=unsafe{std::mem::zeroed()};
    entry.dwSize=std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut out=Vec::new();
    let mut ok=unsafe{Process32FirstW(handle.as_raw_handle(),&mut entry)!=0};
    while ok {
        let end=entry.szExeFile.iter().position(|value|*value==0).unwrap_or(entry.szExeFile.len());
        let name=String::from_utf16_lossy(&entry.szExeFile[..end]);
        if name.to_lowercase().contains(&filter) { out.push(json!({"pid":entry.th32ProcessID,"ppid":entry.th32ParentProcessID,"name":name})); }
        ok=unsafe{Process32NextW(handle.as_raw_handle(),&mut entry)!=0};
    }
    let truncated=out.len()>limit;
    out.truncate(limit);
    Ok(json!({"processes":out,"truncated":truncated,"supported":true}))
}

#[cfg(not(any(target_os="linux",target_os="macos",windows)))]
fn processes(_:&Value)->Result<Value>{Ok(json!({"processes":[],"truncated":false,"supported":false}))}

fn current_ppid() -> Option<u32> {
    #[cfg(unix)]
    {
        Some(unsafe { libc::getppid() } as u32)
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::{AsRawHandle, FromRawHandle};
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        };
        let pid = std::process::id();
        let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if raw == INVALID_HANDLE_VALUE {
            return None;
        }
        let handle = unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(raw) };
        let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = unsafe { Process32FirstW(handle.as_raw_handle(), &mut entry) != 0 };
        while ok {
            if entry.th32ProcessID == pid {
                return Some(entry.th32ParentProcessID);
            }
            ok = unsafe { Process32NextW(handle.as_raw_handle(), &mut entry) != 0 };
        }
        None
    }
    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

fn current_exe_path() -> Option<String> {
    std::env::current_exe()
        .ok()
        .map(|p| crate::tools::file_edit::display_path(&p))
}

fn host_name() -> Option<String> {
    #[cfg(unix)]
    {
        let mut buf = [0u8; 256];
        if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0 {
            let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            let name = String::from_utf8_lossy(&buf[..end]).trim().to_owned();
            if !name.is_empty() {
                return Some(name);
            }
        }
        None
    }
    #[cfg(windows)]
    {
        std::env::var("COMPUTERNAME")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    }
    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

fn process_rss_bytes() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                let kb = rest.split_whitespace().next()?.parse::<u64>().ok()?;
                return Some(kb.saturating_mul(1024));
            }
        }
        None
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut pmc: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) };
        (ok != 0).then_some(pmc.WorkingSetSize as u64)
    }
    #[cfg(target_os = "macos")]
    {
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } == 0 && usage.ru_maxrss > 0 {
            Some(usage.ru_maxrss as u64)
        } else {
            None
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        None
    }
}

fn system_load_avg() -> Option<Value> {
    #[cfg(target_os = "linux")]
    {
        let raw = std::fs::read_to_string("/proc/loadavg").ok()?;
        let mut parts = raw.split_whitespace();
        let one: f64 = parts.next()?.parse().ok()?;
        let five: f64 = parts.next()?.parse().ok()?;
        let fifteen: f64 = parts.next()?.parse().ok()?;
        Some(json!({ "one": one, "five": five, "fifteen": fifteen }))
    }
    #[cfg(target_os = "macos")]
    {
        let mut avg = [0.0f64; 3];
        if unsafe { libc::getloadavg(avg.as_mut_ptr(), 3) } == 3 {
            Some(json!({ "one": avg[0], "five": avg[1], "fifteen": avg[2] }))
        } else {
            None
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

fn system_memory() -> Value {
    #[cfg(target_os = "linux")]
    {
        let Ok(raw) = std::fs::read_to_string("/proc/meminfo") else {
            return json!({ "supported": false });
        };
        let mut total_kb: Option<u64> = None;
        let mut avail_kb: Option<u64> = None;
        let mut free_kb: u64 = 0;
        let mut buffers_kb: u64 = 0;
        let mut cached_kb: u64 = 0;
        for line in raw.lines() {
            let mut parts = line.split_whitespace();
            let Some(key) = parts.next() else { continue };
            let Some(val) = parts.next().and_then(|v| v.parse::<u64>().ok()) else {
                continue;
            };
            match key {
                "MemTotal:" => total_kb = Some(val),
                "MemAvailable:" => avail_kb = Some(val),
                "MemFree:" => free_kb = val,
                "Buffers:" => buffers_kb = val,
                "Cached:" => cached_kb = val,
                _ => {}
            }
        }
        let Some(total_kb) = total_kb else {
            return json!({ "supported": false });
        };
        let total = total_kb.saturating_mul(1024);
        let avail = avail_kb
            .unwrap_or_else(|| free_kb.saturating_add(buffers_kb).saturating_add(cached_kb))
            .saturating_mul(1024)
            .min(total);
        let used = total.saturating_sub(avail);
        let used_pct = if total == 0 {
            0.0
        } else {
            ((used as f64 / total as f64) * 1000.0).round() / 10.0
        };
        json!({
            "total_bytes": total,
            "available_bytes": avail,
            "used_bytes": used,
            "used_percent": used_pct,
            "supported": true,
        })
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::ProcessStatus::{
            K32GetPerformanceInfo, PERFORMANCE_INFORMATION,
        };
        let mut info: PERFORMANCE_INFORMATION = unsafe { std::mem::zeroed() };
        info.cb = std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32;
        if unsafe { K32GetPerformanceInfo(&mut info, info.cb) } == 0 {
            return json!({ "supported": false });
        }
        let page = info.PageSize as u64;
        let total = (info.PhysicalTotal as u64).saturating_mul(page);
        let avail = (info.PhysicalAvailable as u64).saturating_mul(page).min(total);
        let used = total.saturating_sub(avail);
        let used_pct = if total == 0 {
            0.0
        } else {
            ((used as f64 / total as f64) * 1000.0).round() / 10.0
        };
        json!({
            "total_bytes": total,
            "available_bytes": avail,
            "used_bytes": used,
            "used_percent": used_pct,
            "supported": true,
        })
    }
    #[cfg(target_os = "macos")]
    {
        let mut memsize: u64 = 0;
        let mut len = std::mem::size_of::<u64>();
        let ok = unsafe {
            libc::sysctlbyname(
                c"hw.memsize".as_ptr(),
                (&mut memsize as *mut u64).cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if ok == 0 && memsize > 0 {
            json!({
                "total_bytes": memsize,
                "available_bytes": Value::Null,
                "used_bytes": Value::Null,
                "used_percent": Value::Null,
                "supported": true,
            })
        } else {
            json!({ "supported": false })
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        json!({ "supported": false })
    }
}

fn self_listening_ports() -> Vec<Value> {
    #[cfg(target_os = "linux")]
    {
        use std::collections::HashSet;
        let mut inodes = HashSet::new();
        if let Ok(entries) = std::fs::read_dir("/proc/self/fd") {
            for entry in entries.flatten() {
                if let Ok(target) = std::fs::read_link(entry.path())
                    && let Some(raw) = target.to_str()
                    && let Some(inner) = raw.strip_prefix("socket:[").and_then(|s| s.strip_suffix(']'))
                    && let Ok(inode) = inner.parse::<u64>()
                {
                    inodes.insert(inode);
                }
            }
        }
        if inodes.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (file, proto) in [("/proc/net/tcp", "tcp"), ("/proc/net/tcp6", "tcp6")] {
            let Ok(text) = std::fs::read_to_string(file) else {
                continue;
            };
            for line in text.lines().skip(1) {
                let c: Vec<_> = line.split_whitespace().collect();
                if c.get(3) != Some(&"0A") {
                    continue;
                }
                let Some(inode) = c.get(9).and_then(|v| v.parse::<u64>().ok()) else {
                    continue;
                };
                if !inodes.contains(&inode) {
                    continue;
                }
                let Some((addr, hex)) = c.get(1).and_then(|v| v.rsplit_once(':')) else {
                    continue;
                };
                let Ok(port) = u16::from_str_radix(hex, 16) else {
                    continue;
                };
                let ip = if proto == "tcp" {
                    u32::from_str_radix(addr, 16)
                        .ok()
                        .map(|v| std::net::Ipv4Addr::from(v.to_ne_bytes()).to_string())
                } else {
                    decode_v6(addr)
                };
                let Some(ip) = ip else { continue };
                out.push(json!({ "protocol": proto, "address": ip, "port": port }));
            }
        }
        out.sort_by_key(|v| {
            (
                v["port"].as_u64(),
                v["protocol"].as_str().map(str::to_owned),
                v["address"].as_str().map(str::to_owned),
            )
        });
        out
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        let pid = std::process::id() as u64;
        listening_ports(&json!({}))
            .ok()
            .and_then(|v| v["ports"].as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .filter(|row| row["pid"].as_u64() == Some(pid))
            .map(|row| {
                json!({
                    "protocol": row["protocol"],
                    "address": row["address"],
                    "port": row["port"],
                })
            })
            .collect()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        Vec::new()
    }
}

fn local_non_loopback_ips() -> Vec<String> {
    use std::collections::BTreeSet;
    let mut ips = BTreeSet::new();
    #[cfg(unix)]
    {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        if unsafe { libc::getifaddrs(&mut ifap) } == 0 {
            let mut cur = ifap;
            while !cur.is_null() {
                let ifa = unsafe { &*cur };
                if !ifa.ifa_addr.is_null() {
                    let family = unsafe { (*ifa.ifa_addr).sa_family } as i32;
                    if family == libc::AF_INET {
                        let sin = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in) };
                        let ip = std::net::Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                        if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local() {
                            ips.insert(ip.to_string());
                        }
                    } else if family == libc::AF_INET6 {
                        let sin6 = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in6) };
                        let ip = std::net::Ipv6Addr::from(sin6.sin6_addr.s6_addr);
                        let is_link_local = (ip.segments()[0] & 0xffc0) == 0xfe80;
                        if !ip.is_loopback() && !ip.is_unspecified() && !is_link_local {
                            ips.insert(ip.to_string());
                        }
                    }
                }
                cur = ifa.ifa_next;
            }
            unsafe { libc::freeifaddrs(ifap) };
        }
    }
    #[cfg(not(unix))]
    {
        for target in ["8.8.8.8:80", "1.1.1.1:80"] {
            if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0")
                && sock.connect(target).is_ok()
                && let Ok(local) = sock.local_addr()
            {
                let ip = local.ip();
                if !ip.is_loopback() && !ip.is_unspecified() {
                    ips.insert(ip.to_string());
                    break;
                }
            }
        }
    }
    ips.into_iter().collect()
}

fn host_proxy_env_names() -> Vec<String> {
    const NAMES: &[&str] = &[
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "no_proxy",
    ];
    NAMES
        .iter()
        .filter(|name| {
            std::env::var(name)
                .ok()
                .is_some_and(|v| !v.trim().is_empty())
        })
        .map(|name| (*name).to_owned())
        .collect()
}

fn host_status(args: &Value) -> Result<Value> {
    let identity = runtime_identity();
    let include_network = args
        .get("include_network")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let workspace_root = args["workspace_root"].as_str().map(|raw| {
        let stripped = crate::tools::file_edit::strip_verbatim_prefix(Path::new(raw));
        crate::tools::file_edit::display_path(&stripped)
    });
    let disk = if args.get("path").and_then(Value::as_str).is_some() {
        Some(disk_space(args)?)
    } else {
        disk_space(args).ok()
    };
    let rss_bytes = process_rss_bytes();
    let rss_mb = rss_bytes.map(|b| ((b as f64 / (1024.0 * 1024.0)) * 10.0).round() / 10.0);
    let self_ports = self_listening_ports();
    let local_ips = if include_network {
        local_non_loopback_ips()
    } else {
        Vec::new()
    };
    Ok(json!({
        "self": {
            "app_name": identity.app_name,
            "package_name": identity.package_name,
            "version": identity.version,
            "pid": identity.pid,
            "ppid": current_ppid(),
            "exe_path": current_exe_path(),
            "workspace_root": workspace_root,
            "launch_mode": identity.launch_mode,
            "isolated": identity.isolated,
            "listen_addr": identity.listen_addr,
            "port": identity.port,
            "base_url": identity.base_url,
            "agent_url": identity.agent_url,
            "mcp_listen_addr": identity.mcp_listen_addr,
            "mcp_port": identity.mcp_port,
            "started_at_ms": identity.started_at_ms,
            "uptime_secs": identity.uptime_secs,
            "rss_bytes": rss_bytes,
            "rss_mb": rss_mb,
            "listening_ports": self_ports,
        },
        "host": {
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "family": std::env::consts::FAMILY,
            "hostname": host_name(),
            "cpu_cores": std::thread::available_parallelism().ok().map(|n| n.get()),
            "load_avg": system_load_avg(),
            "memory": system_memory(),
            "disk": disk,
            "local_ips": local_ips,
            "proxy_env_names": host_proxy_env_names(),
        }
    }))
}

pub fn definitions()->Vec<Value>{vec![
json!({"name":"sys_disk_space","description":"Get filesystem capacity using native OS APIs; replaces df -h.","inputSchema":{"type":"object","properties":{"path":{"type":"string","default":"."}}},"outputSchema":{"type":"object","required":["path","total_bytes","available_bytes","free_bytes","available_gb","used_percent"],"properties":{"path":{"type":"string"},"total_bytes":{"type":"integer"},"available_bytes":{"type":"integer"},"free_bytes":{"type":"integer"},"available_gb":{"type":"number"},"used_percent":{"type":"number"}}}}),
json!({"name":"sys_which","description":"Find up to 32 executable names on PATH without starting a subprocess; honors PATHEXT on Windows.","inputSchema":{"type":"object","required":["names"],"properties":{"names":{"type":"array","items":{"type":"string"},"maxItems":32}}},"outputSchema":{"type":"object","required":["found"],"properties":{"found":{"type":"object","additionalProperties":{"type":["string","null"]}}}}}),
json!({"name":"sys_listening_ports","description":"List TCP listeners from native OS tables. Unsupported platforms return supported:false.","inputSchema":{"type":"object","properties":{"port":{"type":"integer","minimum":0,"maximum":65535},"loopback_only":{"type":"boolean","default":false}}},"outputSchema":{"type":"object","required":["ports","supported"],"properties":{"ports":{"type":"array","items":{"type":"object","required":["protocol","address","port"],"properties":{"protocol":{"enum":["tcp","tcp6"]},"address":{"type":"string"},"port":{"type":"integer"},"pid":{"type":"integer"},"process":{"type":"string"}}}},"supported":{"type":"boolean"}}}}),
json!({"name":"sys_processes","description":"List bounded process ID, parent ID, short name and state only. Command lines and arguments are never read or returned.","inputSchema":{"type":"object","properties":{"filter":{"type":"string","maxLength":256},"limit":{"type":"integer","minimum":1,"maximum":1000,"default":200}}},"outputSchema":{"type":"object","required":["processes","truncated","supported"],"properties":{"processes":{"type":"array","items":{"type":"object","required":["pid","name"],"properties":{"pid":{"type":"integer"},"ppid":{"type":"integer"},"name":{"type":"string"},"state":{"type":"string"}}}},"truncated":{"type":"boolean"},"supported":{"type":"boolean"}}}}),
json!({"name":"sys_host_status","description":"Return QuickAgent's live self-identity (app name, version, PID, exact listening port/URL, uptime, process memory, own listening sockets) and host system status (OS, arch, hostname, CPU cores, load avg, memory, disk space, non-loopback IPs, proxy env names without secrets).","inputSchema":{"type":"object","properties":{"path":{"type":"string","description":"Optional directory or file path for disk usage check (defaults to workspace root)."},"include_network":{"type":"boolean","default":true,"description":"Include non-loopback local IP addresses."}}},"outputSchema":{"type":"object","required":["self","host"],"properties":{"self":{"type":"object","required":["app_name","package_name","version","pid","isolated","started_at_ms","uptime_secs","listening_ports"],"properties":{"app_name":{"type":"string"},"package_name":{"type":"string"},"version":{"type":"string"},"pid":{"type":"integer"},"ppid":{"type":["integer","null"]},"exe_path":{"type":["string","null"]},"workspace_root":{"type":["string","null"]},"launch_mode":{"type":["string","null"]},"isolated":{"type":"boolean"},"listen_addr":{"type":["string","null"]},"port":{"type":["integer","null"]},"base_url":{"type":["string","null"]},"agent_url":{"type":["string","null"]},"mcp_listen_addr":{"type":["string","null"]},"mcp_port":{"type":["integer","null"]},"started_at_ms":{"type":"integer"},"uptime_secs":{"type":"integer"},"rss_bytes":{"type":["integer","null"]},"rss_mb":{"type":["number","null"]},"listening_ports":{"type":"array","items":{"type":"object","required":["protocol","address","port"],"properties":{"protocol":{"enum":["tcp","tcp6"]},"address":{"type":"string"},"port":{"type":"integer"}}}}}},"host":{"type":"object","required":["os","arch","family","memory","local_ips","proxy_env_names"],"properties":{"os":{"type":"string"},"arch":{"type":"string"},"family":{"type":"string"},"hostname":{"type":["string","null"]},"cpu_cores":{"type":["integer","null"]},"load_avg":{"type":["object","null"]},"memory":{"type":"object"},"disk":{"type":["object","null"]},"local_ips":{"type":"array","items":{"type":"string"}},"proxy_env_names":{"type":"array","items":{"type":"string"}}}}}}})
]}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn native_disk_probe_reports_consistent_capacities() {
        let result=disk_space(&json!({"path":"."})).unwrap();
        assert!(result["total_bytes"].as_u64().unwrap()>0);
        assert!(result["available_bytes"].as_u64().unwrap()<=result["total_bytes"].as_u64().unwrap());
        assert!(result["used_percent"].as_f64().unwrap().is_finite());
    }

    #[test]
    fn which_resolves_path_and_reports_missing_as_null() {
        let result=which(&json!({"names":[if cfg!(windows){"git.exe"}else{"git"},"__definitely_missing_binary_xyz__"]})).unwrap();
        let found=&result["found"];
        assert!(found[if cfg!(windows){"git.exe"}else{"git"}].as_str().is_some());
        assert!(found["__definitely_missing_binary_xyz__"].is_null());
        assert!(which(&json!({"names":["../git"]})).is_err());
        assert!(which(&json!({"names":vec!["git";33]})).is_err());
    }

    #[test]
    #[cfg(any(target_os = "linux", windows))]
    fn listener_probe_finds_a_bound_loopback_port() {
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();
        let port=listener.local_addr().unwrap().port();
        let result=listening_ports(&json!({"port":port,"loopback_only":true})).unwrap();
        assert_eq!(result["supported"],true);
        assert!(result["ports"].as_array().unwrap().iter().any(|entry|entry["port"]==port));
        drop(listener);
    }

#[cfg(not(any(target_os = "linux", windows)))]
    #[test]
    fn unsupported_listener_probe_degrades_without_error() {
        let result=listening_ports(&json!({})).unwrap();
        assert_eq!(result["supported"],false);
        assert_eq!(result["ports"].as_array().unwrap().len(),0);
    }

    #[test]
    fn process_probe_includes_test_process_without_command_line() {
        let pid=std::process::id();
        let result=processes(&json!({"filter":"","limit":1000})).unwrap();
        assert_eq!(result["supported"],true);
        let process=result["processes"].as_array().unwrap().iter().find(|entry|entry["pid"]==pid).expect("test process appears in native process table");
        assert!(process["name"].as_str().is_some_and(|name|!name.is_empty()));
        assert!(process.get("cmdline").is_none());
        assert!(process.get("args").is_none());
        assert!(processes(&json!({"filter":"x".repeat(257)})).is_err());
    }

    #[test]
    fn format_urls_handles_ipv4_ipv6_and_unspecified_binds() {
        let (base, agent) = format_urls_for_addr("127.0.0.1:41201".parse().unwrap());
        assert_eq!(base, "http://127.0.0.1:41201");
        assert_eq!(agent, "http://127.0.0.1:41201/agent/");

        let (base, agent) = format_urls_for_addr("0.0.0.0:8080".parse().unwrap());
        assert_eq!(base, "http://127.0.0.1:8080");
        assert_eq!(agent, "http://127.0.0.1:8080/agent/");

        let (base, agent) = format_urls_for_addr("[::]:9090".parse().unwrap());
        assert_eq!(base, "http://[::1]:9090");
        assert_eq!(agent, "http://[::1]:9090/agent/");

        let (base, agent) = format_urls_for_addr("[::1]:9091".parse().unwrap());
        assert_eq!(base, "http://[::1]:9091");
        assert_eq!(agent, "http://[::1]:9091/agent/");
    }

    #[test]
    fn host_status_reports_self_identity_ports_and_host_metrics() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        set_launch_mode("isolated", true);
        set_listen_addr(addr);

        let result = execute(
            "sys_host_status",
            &json!({ "workspace_root": r"\\?\C:\Users\Demo\project", "include_network": false }),
        )
        .unwrap();

        let self_info = &result["self"];
        assert_eq!(self_info["app_name"], APP_NAME);
        assert_eq!(self_info["package_name"], env!("CARGO_PKG_NAME"));
        assert_eq!(self_info["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(self_info["pid"], std::process::id());
        assert_eq!(self_info["listen_addr"], addr.to_string());
        assert_eq!(self_info["port"], addr.port());
        assert_eq!(
            self_info["base_url"],
            format!("http://127.0.0.1:{}", addr.port())
        );
        assert_eq!(
            self_info["agent_url"],
            format!("http://127.0.0.1:{}/agent/", addr.port())
        );
        assert_eq!(self_info["isolated"], true);
        assert_eq!(self_info["launch_mode"], "isolated");
        // Verify Windows verbatim prefix stripping on workspace_root.
        assert!(!self_info["workspace_root"]
            .as_str()
            .unwrap()
            .starts_with(r"\\?\"));

        #[cfg(any(target_os = "linux", windows))]
        {
            let own_ports = self_info["listening_ports"].as_array().unwrap();
            assert!(
                own_ports.iter().any(|p| p["port"] == addr.port()),
                "expected bound test port {} in self.listening_ports: {own_ports:?}",
                addr.port()
            );
        }

        let host = &result["host"];
        assert_eq!(host["os"], std::env::consts::OS);
        assert_eq!(host["arch"], std::env::consts::ARCH);
        assert!(host["cpu_cores"].as_u64().is_some_and(|c| c >= 1));
        assert_eq!(host["local_ips"].as_array().unwrap().len(), 0);
        assert!(host["proxy_env_names"].is_array());
        #[cfg(target_os = "linux")]
        {
            assert_eq!(host["memory"]["supported"], true);
            assert!(host["memory"]["total_bytes"].as_u64().unwrap() > 0);
            assert!(self_info["rss_bytes"].as_u64().unwrap() > 0);
        }

        drop(listener);
    }
}
