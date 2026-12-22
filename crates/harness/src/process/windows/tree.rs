//! A Store (MSIX) program, as winget installs PowerShell 7, runs in its package's own job however it was
//! started, and so does what it starts: ending our job misses them all. Their parentage still finds them.

use crate::windows_process::processes;
use std::os::windows::io::{AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    TerminateProcess,
};

/// The open handle keeps the pid from going to another process.
struct Member {
    pid: u32,
    born: u64,
    process: OwnedHandle,
}

impl Member {
    fn new(pid: u32, process: OwnedHandle) -> Self {
        let mut times = [FILETIME::default(); 4];
        let [born, ended, kernel, user] = &mut times;
        unsafe { GetProcessTimes(process.as_raw_handle(), born, ended, kernel, user) };
        let born = u64::from(born.dwHighDateTime) << 32 | u64::from(born.dwLowDateTime);
        Self { pid, born, process }
    }

    fn open(pid: u32) -> Option<Self> {
        let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE;
        let process = unsafe { OpenProcess(access, 0, pid) };
        (!process.is_null())
            .then(|| Self::new(pid, unsafe { OwnedHandle::from_raw_handle(process) }))
    }
}

pub(super) fn end(pid: u32, process: BorrowedHandle<'_>) {
    let Ok(process) = process.try_clone_to_owned() else {
        return;
    };
    let mut family = vec![Member::new(pid, process)];
    let mut ended = 0;
    loop {
        grow(&mut family);
        if ended == family.len() {
            return;
        }
        for member in &family[ended..] {
            unsafe { TerminateProcess(member.process.as_raw_handle(), 1) };
        }
        ended = family.len();
    }
}

fn grow(family: &mut Vec<Member>) {
    let known = family.len();
    let listed = processes().unwrap_or_default();
    let mut at = 0;
    while let Some((parent, born)) = family.get(at).map(|member| (member.pid, member.born)) {
        for &(pid, _) in listed.iter().filter(|(_, of)| *of == parent) {
            if family.iter().all(|member| member.pid != pid)
                && let Some(child) = Member::open(pid).filter(|child| child.born >= born)
            {
                family.push(child);
            }
        }
        at += 1;
    }
    if family.len() == known {
        return;
    }
    // A pid may have changed hands between the listing and its opening: only one listed again under the same parent is ours.
    let again = processes().unwrap_or_default();
    let mut at = known;
    while at < family.len() {
        let pid = family[at].pid;
        let ours = again
            .iter()
            .any(|(id, of)| *id == pid && family[..at].iter().any(|member| member.pid == *of));
        if ours {
            at += 1;
        } else {
            family.remove(at);
        }
    }
}
