//! Process memory snapshot for 004-4.8 operator budgets.
//!
//! On Windows, reports **self + descendant processes** (WebView2 GPU/renderer
//! children) so Task Manager “WebView2” peaks are not invisible to the in-app meter.

use serde::Serialize;

use crate::models::AppErrorDto;

type CmdResult<T> = Result<T, AppErrorDto>;

#[derive(Debug, Clone, Serialize)]
pub struct ProcessMemoryDto {
    /// Working set of the main Argus process only (MiB).
    pub working_set_mb: f64,
    /// Private bytes of the main process (MiB).
    pub private_mb: f64,
    /// Sum of working sets: main process + all descendants (incl. msedgewebview2).
    pub tree_working_set_mb: f64,
    /// Number of processes included in the tree sum.
    pub process_count: u32,
    pub platform: String,
    /// Short note for operators comparing to Task Manager.
    pub note: String,
}

#[tauri::command]
pub fn get_process_memory() -> CmdResult<ProcessMemoryDto> {
    #[cfg(windows)]
    {
        windows_tree_memory()
    }
    #[cfg(not(windows))]
    {
        Ok(ProcessMemoryDto {
            working_set_mb: 0.0,
            private_mb: 0.0,
            tree_working_set_mb: 0.0,
            process_count: 1,
            platform: std::env::consts::OS.into(),
            note: "Tree memory only implemented on Windows".into(),
        })
    }
}

#[cfg(windows)]
fn windows_tree_memory() -> CmdResult<ProcessMemoryDto> {
    use std::collections::{HashMap, HashSet, VecDeque};
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentProcessId, OpenProcess, PROCESS_QUERY_INFORMATION,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };

    unsafe fn ws_of(pid: u32) -> Option<(u64, u64)> {
        // QUERY_LIMITED is enough for GetProcessMemoryInfo; avoid VM_READ.
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            .or_else(|_| OpenProcess(PROCESS_QUERY_INFORMATION, false, pid))
            .ok()?;
        let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let ok = GetProcessMemoryInfo(h, &mut counters, counters.cb);
        let _ = CloseHandle(h);
        if ok.is_err() {
            return None;
        }
        Some((
            counters.WorkingSetSize as u64,
            counters.PagefileUsage as u64,
        ))
    }

    unsafe {
        let self_pid = GetCurrentProcessId();

        // Self via current process handle (always works).
        let mut self_counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        self_counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        GetProcessMemoryInfo(GetCurrentProcess(), &mut self_counters, self_counters.cb).map_err(
            |e| crate::models::AppError::Internal(format!("GetProcessMemoryInfo failed: {e}")),
        )?;
        let self_ws = self_counters.WorkingSetSize as u64;
        let self_priv = self_counters.PagefileUsage as u64;

        // Snapshot process parent map.
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map_err(|e| {
            crate::models::AppError::Internal(format!("CreateToolhelp32Snapshot: {e}"))
        })?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..std::mem::zeroed()
        };
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                children
                    .entry(entry.th32ParentProcessID)
                    .or_default()
                    .push(entry.th32ProcessID);
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);

        // BFS descendants of self.
        let mut tree: HashSet<u32> = HashSet::new();
        let mut q = VecDeque::new();
        tree.insert(self_pid);
        q.push_back(self_pid);
        while let Some(pid) = q.pop_front() {
            if let Some(kids) = children.get(&pid) {
                for &k in kids {
                    if tree.insert(k) {
                        q.push_back(k);
                    }
                }
            }
        }

        let mut tree_ws = self_ws;
        let mut count = 1u32;
        for &pid in &tree {
            if pid == self_pid {
                continue;
            }
            if let Some((ws, _)) = ws_of(pid) {
                tree_ws = tree_ws.saturating_add(ws);
                count += 1;
            }
        }

        let round = |b: u64| ((b as f64 / (1024.0 * 1024.0)) * 10.0).round() / 10.0;

        Ok(ProcessMemoryDto {
            working_set_mb: round(self_ws),
            private_mb: round(self_priv),
            tree_working_set_mb: round(tree_ws),
            process_count: count,
            platform: "windows".into(),
            note: "tree_working_set_mb includes WebView2 child processes (compare to Task Manager total for Argus + WebView2)".into(),
        })
    }
}
