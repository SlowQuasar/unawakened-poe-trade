//! Memory, CPU, thread and handle totals of a process tree, as one JSON line.
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use windows::core::Result;
use windows::Win32::Foundation::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::*;

struct Entry {
    pid: u32,
    parent: u32,
    threads: u32,
    name: String,
}

struct Proc {
    handle: HANDLE,
    cpu_start: u64,
}

fn snapshot() -> Result<Vec<Entry>> {
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?;
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e);
        while more.is_ok() {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            out.push(Entry {
                pid: e.th32ProcessID,
                parent: e.th32ParentProcessID,
                threads: e.cntThreads,
                name: String::from_utf16_lossy(&e.szExeFile[..len]),
            });
            more = Process32NextW(snap, &mut e);
        }
        let _ = CloseHandle(snap);
    }
    Ok(out)
}

fn open(pid: u32) -> Option<HANDLE> {
    unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok() }
}

/// (creation time, CPU time), both in 100 ns units.
fn times(h: HANDLE) -> (u64, u64) {
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    let _ = unsafe { GetProcessTimes(h, &mut created, &mut exited, &mut kernel, &mut user) };
    let n = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
    (n(created), n(kernel) + n(user))
}

fn creation(pid: u32) -> Option<u64> {
    let h = open(pid)?;
    let t = times(h).0;
    let _ = unsafe { CloseHandle(h) };
    Some(t)
}

/// Pids of the roots and all their descendants.
fn tree(all: &[Entry], roots: &[u32]) -> HashSet<u32> {
    let mut found: HashSet<u32> = roots.iter().copied().collect();
    let mut queue = roots.to_vec();
    while let Some(parent) = queue.pop() {
        for e in all.iter().filter(|e| e.parent == parent && e.pid != 0) {
            // A "child" older than its parent only has a reused parent pid.
            let real = match (creation(parent), creation(e.pid)) {
                (Some(p), Some(c)) => c >= p,
                _ => true,
            };
            if real && e.pid != std::process::id() && found.insert(e.pid) {
                queue.push(e.pid);
            }
        }
    }
    found
}

/// (private bytes, working set, private working set if Windows reports it).
fn memory(h: HANDLE) -> (usize, usize, Option<usize>) {
    unsafe {
        let mut m = PROCESS_MEMORY_COUNTERS_EX2::default();
        let size = size_of_val(&m) as u32;
        if GetProcessMemoryInfo(h, &mut m as *mut _ as *mut _, size).is_ok() {
            return (m.PrivateUsage, m.WorkingSetSize, Some(m.PrivateWorkingSetSize));
        }
        let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
        let size = size_of_val(&m) as u32;
        let _ = GetProcessMemoryInfo(h, &mut m as *mut _ as *mut _, size);
        (m.PrivateUsage, m.WorkingSetSize, None)
    }
}

fn fail(why: &str) -> ! {
    eprintln!("{why}\nusage: measure (--pid N | --name EXE) [--seconds N]");
    std::process::exit(2)
}

fn main() -> Result<()> {
    let (mut pid, mut name, mut seconds) = (None, None, 10.0f64);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let v = args.next().unwrap_or_else(|| fail(&format!("bad argument {a}")));
        match a.as_str() {
            "--pid" => pid = Some(v.parse::<u32>().unwrap_or_else(|_| fail("bad --pid"))),
            "--name" => name = Some(v.trim_end_matches(".exe").to_lowercase()),
            "--seconds" => seconds = v.parse().unwrap_or_else(|_| fail("bad --seconds")),
            _ => fail(&format!("unknown argument {a}")),
        }
    }
    let interval = Duration::try_from_secs_f64(seconds).unwrap_or_else(|_| fail("bad --seconds"));

    let all = snapshot()?;
    let roots: Vec<u32> = match (pid, &name) {
        (Some(p), None) => all.iter().filter(|e| e.pid == p).map(|e| e.pid).collect(),
        (None, Some(n)) => all
            .iter()
            .filter(|e| e.name.to_lowercase().trim_end_matches(".exe") == n)
            .map(|e| e.pid)
            .collect(),
        _ => fail("give exactly one of --pid and --name"),
    };
    if roots.is_empty() {
        fail("no such process");
    }

    // Open handles keep the CPU time of processes that exit during the interval.
    let mut procs: HashMap<u32, Proc> = HashMap::new();
    for pid in tree(&all, &roots) {
        if let Some(handle) = open(pid) {
            procs.insert(pid, Proc { handle, cpu_start: times(handle).1 });
        }
    }
    let start = Instant::now();
    std::thread::sleep(interval);

    let cpu_known: u64 = procs.values().map(|p| times(p.handle).1 - p.cpu_start).sum();
    let elapsed = start.elapsed().as_secs_f64();
    let all = snapshot()?;
    let alive: Vec<u32> = roots.iter().copied().filter(|r| all.iter().any(|e| e.pid == *r)).collect();
    let live = tree(&all, &alive);

    let mut cpu = cpu_known;
    let (mut private, mut ws, mut private_ws) = (0, 0, Some(0));
    let (mut threads, mut handles, mut inaccessible) = (0, 0, 0);
    for e in all.iter().filter(|e| live.contains(&e.pid)) {
        threads += e.threads;
        let handle = match procs.get(&e.pid) {
            Some(p) => p.handle,
            None => match open(e.pid) {
                // Started during the interval: all of its CPU time counts.
                Some(h) => {
                    cpu += times(h).1;
                    h
                }
                None => {
                    inaccessible += 1;
                    continue;
                }
            },
        };
        let (p, w, pw) = memory(handle);
        private += p;
        ws += w;
        private_ws = private_ws.zip(pw).map(|(a, b)| a + b);
        let mut n = 0;
        let _ = unsafe { GetProcessHandleCount(handle, &mut n) };
        handles += n;
    }

    let mb = |b: usize| b as f64 / 1048576.0;
    println!(
        "{{\"roots\":{alive:?},\"processes\":{},\"inaccessible\":{inaccessible},\"seconds\":{elapsed:.2},\
         \"private_mb\":{:.2},\"private_ws_mb\":{},\"ws_mb\":{:.2},\"cpu_pct_one_core\":{:.2},\
         \"threads\":{threads},\"handles\":{handles}}}",
        live.len(),
        mb(private),
        private_ws.map_or("null".into(), |b| format!("{:.2}", mb(b))),
        mb(ws),
        cpu as f64 / 1e7 / elapsed * 100.0,
    );
    Ok(())
}
