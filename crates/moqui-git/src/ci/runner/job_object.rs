/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

//! A step's processes on Windows: a job object holds the shell and all it starts, whatever group or console they take,
//! so all of them end with the step (on Unix the process group, and `end_leftovers` for what left it).

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::process::Child;

use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
    TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

/// The job object of a step. Its processes end when it is dropped, and when the runner itself ends.
pub(super) struct StepProcesses(Option<OwnedHandle>);

impl StepProcesses {
    /// Take in `child`, just started, and what it starts from now on: what the shell started in the instant before it was
    /// taken in is not held. A shell that ended already is in none.
    pub(super) fn of(child: &mut Child) -> Self {
        match holding(child) {
            Ok(job) => Self(Some(job)),
            Err(err) => {
                if matches!(child.try_wait(), Ok(None)) {
                    tracing::warn!("the step's processes are not held together, some may outlive it: {err}");
                }
                Self(None)
            }
        }
    }

    /// End every process of the step.
    pub(super) fn end(&self) {
        if let Some(job) = &self.0 {
            // SAFETY: the handle is open while `self` is borrowed, and the call takes no pointer.
            if unsafe { TerminateJobObject(job.as_raw_handle(), 1) } == 0 {
                tracing::warn!(
                    "the step's processes were not ended: {}",
                    std::io::Error::last_os_error()
                );
            }
        }
    }
}

fn holding(child: &Child) -> std::io::Result<OwnedHandle> {
    // SAFETY: both pointers may be null: no security attributes (the handle is not inherited) and no name.
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: a new handle that nothing else owns.
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let size = u32::try_from(std::mem::size_of_val(&limits)).map_err(std::io::Error::other)?;
    // SAFETY: the handle is open while `job` lives, and `limits` is the structure of this class, of `size` bytes.
    let set = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&limits).cast(),
            size,
        )
    };
    // SAFETY: both handles are open while `job` and `child` live.
    if set == 0 || unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(job)
}
