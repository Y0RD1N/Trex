//! Datos del equipo que se enseñan en la pantalla de Estado.
use trex_protocol::Memory;

/// El nombre del equipo, el que ven los móviles.
pub fn host_name() -> String {
    #[cfg(unix)]
    {
        let mut buffer = [0u8; 256];
        // SAFETY: el búfer es nuestro y se pasa su tamaño; `gethostname` no escribe más allá.
        if unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) } == 0 {
            let name = buffer.split(|byte| *byte == 0).next().unwrap_or_default();
            if !name.is_empty() { return String::from_utf8_lossy(name).into_owned(); }
        }
    }
    std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_else(|_| "este equipo".into())
}

/// Lo que ocupan el servidor y todo lo que ha lanzado, y lo que le queda libre al equipo.
pub fn memory() -> Memory {
    let processes = here::processes();
    let own = std::process::id();
    let server = processes.iter().find(|process| process.pid == own).map_or(0, |process| process.memory);
    let agents = descendants(&processes, own).iter().map(|process| process.memory).sum();
    let (free, total) = here::free_and_total();
    Memory { server, agents, free, total }
}

/// Procesos lanzados por el servidor que siguen vivos.
#[cfg(target_os = "linux")]
pub fn children() -> usize { descendants(&here::processes(), std::process::id()).len() }

#[derive(Clone, Copy, Debug, PartialEq)]
struct Process {
    pid: u32,
    parent: u32,
    /// Cuándo arrancó, donde el sistema no olvida quién lanzó a quién aunque el número ya sea de otro.
    since: u64,
    memory: u64,
}

#[cfg(target_os = "linux")]
mod here {
    use super::{Process, parent_and_pages};

    pub fn free_and_total() -> (u64, u64) {
        let meminfo = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let kilobytes = |name: &str| meminfo.lines().find_map(|line| line.strip_prefix(name)?.trim().strip_suffix(" kB")?.parse::<u64>().ok()).unwrap_or(0);
        (kilobytes("MemAvailable:") * 1024, kilobytes("MemTotal:") * 1024)
    }

    pub fn processes() -> Vec<Process> {
        // En una Raspberry Pi 5 las páginas son de 16 KB, no de 4.
        // SAFETY: `sysconf` solo lee un valor del sistema.
        let page = u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap_or(4096);
        std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|entry| {
            let pid = entry.file_name().to_str()?.parse().ok()?;
            let stat = std::fs::read_to_string(entry.path().join("stat")).ok()?;
            let (parent, pages) = parent_and_pages(&stat)?;
            Some(Process { pid, parent, since: 0, memory: pages * page })
        }).collect()
    }
}

#[cfg(windows)]
mod here {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    use super::Process;

    pub fn free_and_total() -> (u64, u64) {
        let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        // SAFETY: la estructura es nuestra y lleva puesto su tamaño.
        if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 { return (0, 0); }
        (status.ullAvailPhys, status.ullTotalPhys)
    }

    pub fn processes() -> Vec<Process> {
        let mut found = Vec::new();
        // SAFETY: la lista se cierra al terminar y la estructura lleva puesto su tamaño.
        unsafe {
            let list = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if list == INVALID_HANDLE_VALUE { return found; }
            let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut more = Process32FirstW(list, &mut entry);
            while more != 0 {
                // La consola que Windows pone a cada programa de terminal no es de ningún asistente.
                let console = String::from_utf16_lossy(&entry.szExeFile).trim_end_matches('\0').eq_ignore_ascii_case("conhost.exe");
                // A los del sistema no se puede entrar, pero esos no son nuestros.
                if let Some((since, memory)) = since_and_memory(entry.th32ProcessID).filter(|_| !console) {
                    found.push(Process { pid: entry.th32ProcessID, parent: entry.th32ParentProcessID, since, memory });
                }
                more = Process32NextW(list, &mut entry);
            }
            CloseHandle(list);
        }
        found
    }

    fn since_and_memory(pid: u32) -> Option<(u64, u64)> {
        // SAFETY: el proceso se cierra siempre y las estructuras son nuestras.
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() { return None; }
            let (mut created, mut other) = (FILETIME::default(), [FILETIME::default(); 3]);
            let [exited, kernel, user] = &mut other;
            let mut memory = PROCESS_MEMORY_COUNTERS::default();
            let known = GetProcessTimes(process, &mut created, exited, kernel, user) != 0
                && GetProcessMemoryInfo(process, &mut memory, size_of::<PROCESS_MEMORY_COUNTERS>() as u32) != 0;
            CloseHandle(process);
            // Uno que ya terminó sigue en la lista mientras alguien lo tenga abierto.
            let ended = other[0].dwLowDateTime != 0 || other[0].dwHighDateTime != 0;
            (known && !ended).then_some((u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime), memory.WorkingSetSize as u64))
        }
    }
}

#[cfg(target_os = "macos")]
mod here {
    use super::Process;

    pub fn free_and_total() -> (u64, u64) {
        // SAFETY: cada llamada recibe un búfer nuestro y su tamaño.
        unsafe {
            let (mut total, mut size) = (0u64, size_of::<u64>());
            if libc::sysctl([libc::CTL_HW, libc::HW_MEMSIZE].as_mut_ptr(), 2, (&raw mut total).cast(), &mut size, std::ptr::null_mut(), 0) != 0 { return (0, 0); }
            let mut pages: libc::vm_statistics64 = std::mem::zeroed();
            let mut count = libc::HOST_VM_INFO64_COUNT;
            #[expect(deprecated, reason = "libc prefiere otra crate entera para esta sola función")]
            let host = libc::mach_host_self();
            if libc::host_statistics64(host, libc::HOST_VM_INFO64, (&raw mut pages).cast(), &mut count) != libc::KERN_SUCCESS { return (0, total); }
            // Lo inactivo se suelta en cuanto alguien lo pide.
            let page = u64::try_from(libc::sysconf(libc::_SC_PAGESIZE)).unwrap_or(16_384);
            ((u64::from(pages.free_count) + u64::from(pages.inactive_count)) * page, total)
        }
    }

    pub fn processes() -> Vec<Process> {
        // SAFETY: con un búfer nulo solo dice cuántos hay; después recibe uno nuestro y su tamaño.
        let pids = unsafe {
            let total = libc::proc_listallpids(std::ptr::null_mut(), 0);
            let mut pids = vec![0i32; usize::try_from(total).unwrap_or(0) + 64];
            let filled = libc::proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * size_of::<i32>()) as i32);
            pids.truncate(usize::try_from(filled).unwrap_or(0));
            pids
        };
        pids.into_iter().filter_map(|pid| {
            // SAFETY: la estructura es nuestra y se pasa su tamaño. De los procesos ajenos no dice nada.
            unsafe {
                let mut info: libc::proc_taskallinfo = std::mem::zeroed();
                let size = size_of::<libc::proc_taskallinfo>() as i32;
                if libc::proc_pidinfo(pid, libc::PROC_PIDTASKALLINFO, 0, (&raw mut info).cast(), size) != size { return None; }
                Some(Process { pid: pid.try_into().ok()?, parent: info.pbsd.pbi_ppid, since: info.pbsd.pbi_start_tvsec, memory: info.ptinfo.pti_resident_size })
            }
        }).collect()
    }
}

/// De `/proc/<pid>/stat`. El nombre del programa va entre paréntesis y puede llevar espacios y más paréntesis.
#[cfg(any(target_os = "linux", test))]
fn parent_and_pages(stat: &str) -> Option<(u32, u64)> {
    let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    // Un proceso que ya terminó y nadie ha recogido no cuenta.
    if *fields.first()? == "Z" { return None; }
    Some((fields.get(1)?.parse().ok()?, fields.get(21)?.parse().ok()?))
}

/// Todo lo que cuelga de `root`. Un proceso anterior al que figura como su padre no es suyo: aquel ya murió y
/// su número pasó a otro.
fn descendants(processes: &[Process], root: u32) -> Vec<Process> {
    let mut found: Vec<Process> = Vec::new();
    let mut pending: Vec<Process> = processes.iter().filter(|process| process.pid == root).copied().collect();
    while let Some(parent) = pending.pop() {
        for process in processes.iter().filter(|process| process.parent == parent.pid && process.since >= parent.since) {
            if process.pid == root || found.iter().any(|known| known.pid == process.pid) { continue; }
            found.push(*process);
            pending.push(*process);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_name_does_not_confuse_the_fields() {
        let rest = "S 41 100 100 0 -1 4194560 1 2 3 4 5 6 7 8 20 0 11 0 9 1000000 2560 18446744073709551615";
        assert_eq!(parent_and_pages(&format!("42 (node (claude) x) {rest}")), Some((41, 2560)));
        assert_eq!(parent_and_pages(&format!("42 (node) Z{}", &rest[1..])), None);
        assert_eq!(parent_and_pages("basura"), None);
    }

    #[test]
    fn this_computer_has_a_name() { assert!(!host_name().trim().is_empty()); }

    #[test]
    fn a_child_process_counts_while_it_runs() {
        let mut child = if cfg!(windows) { std::process::Command::new("ping").args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap() }
            else { std::process::Command::new("sleep").arg("30").spawn().unwrap() };
        let is_ours = || descendants(&here::processes(), std::process::id()).iter().any(|process| process.pid == child.id());
        assert!(is_ours());
        // Recién lanzado no ha cargado casi nada, y Linux solo da una cuenta aproximada de lo que ocupa uno tan pequeño.
        let started = std::time::Instant::now();
        let memory = loop {
            let memory = memory();
            if memory.agents > 100 << 10 || started.elapsed().as_secs() > 10 { break memory; }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert!(memory.server > 1 << 20 && memory.agents > 100 << 10, "{memory:?}");
        assert!(memory.free > 0 && memory.total > memory.free && memory.total > memory.server + memory.agents, "{memory:?}");
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!descendants(&here::processes(), std::process::id()).iter().any(|process| process.pid == child.id()));
    }

    #[test]
    fn a_reused_number_does_not_adopt_strangers() {
        let process = |pid, parent, since| Process { pid, parent, since, memory: 1 };
        // El 7 dice que su padre es el 1, pero es más viejo: lo lanzó otro que tuvo ese número. El 1 y el 3 se señalan.
        let all = [process(1, 3, 10), process(2, 1, 11), process(3, 2, 12), process(7, 1, 4), process(8, 7, 20)];
        let found: Vec<u32> = descendants(&all, 1).iter().map(|process| process.pid).collect();
        assert_eq!(found, [2, 3]);
        assert!(descendants(&all, 99).is_empty());
    }
}
