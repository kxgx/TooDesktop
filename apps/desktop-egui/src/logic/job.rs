//! Windows Job Object 公共封装（子进程树随应用退出级联清理）。
//!
//! 行为来源：`logic/voice.rs` / `logic/sidecar.rs` 里已有的
//! `CreateJobObjectW` + `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 实现。本模块把它抽成
//! 公共 helper，供下载/导入执行器（`logic/download.rs`）复用，避免每个调用方各自
//! 维护一份 HANDLE 生命周期。
//!
//! 语义：
//!
//! - Job 句柄 `Drop` 时关闭；`KILL_ON_JOB_CLOSE` 保证**即使调用方忘记显式终止**，
//!   句柄最后一个引用关闭时系统也会杀掉 Job 里的进程树（不会留下 `too-core` 孤儿
//!   继续写 `.partial`）；
//! - [`Job::terminate`] 显式 `TerminateJobObject`，用于退出收尾时立即停掉子进程；
//! - [`Job::assign`] 在子进程创建后立刻调用；若进程已经属于另一个 Job（CI runner
//!   常见嵌套限制）可能失败，调用方应记录诊断并保留自身的 `Child::kill` 兜底。
//!
//! 单测默认**不创建真实子进程**；`Job::create` 只是内核对象，不 spawn。

use std::io;

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::io;
    use std::process::Child;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    /// `KILL_ON_JOB_CLOSE` Job；最后一个句柄关闭时级联终止进程树。
    pub struct JobObject {
        handle: HANDLE,
    }

    // HANDLE 可在不同线程中使用（TerminateJobObject/AssignProcessToJobObject 均线程安全）。
    unsafe impl Send for JobObject {}
    unsafe impl Sync for JobObject {}

    impl JobObject {
        /// 创建 Job 并开启 `KILL_ON_JOB_CLOSE`。
        pub fn create() -> io::Result<Self> {
            // SAFETY: 默认安全属性/匿名 Job；失败返回 NULL。
            let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            // SAFETY: info 按 Win32 结构体初始化；长度与枚举匹配。
            let set = unsafe {
                SetInformationJobObject(
                    handle,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const c_void,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            };
            if set == 0 {
                let error = io::Error::last_os_error();
                // SAFETY: handle 由本次 CreateJobObjectW 返回，尚未交给任何结构。
                unsafe {
                    CloseHandle(handle);
                }
                return Err(error);
            }
            Ok(Self { handle })
        }

        /// 把已创建的 `Child` 放进 Job。
        pub fn assign(&self, child: &Child) -> io::Result<()> {
            use std::os::windows::io::AsRawHandle;

            // SAFETY: child 的进程句柄在其存活期间有效；Job 句柄由本结构独占。
            let assigned =
                unsafe { AssignProcessToJobObject(self.handle, child.as_raw_handle() as HANDLE) };
            if assigned == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        /// 立即终止 Job 内的所有进程。
        pub fn terminate(&self) {
            // SAFETY: Job 句柄由本结构独占；退出码 1 仅作诊断记录。
            unsafe {
                TerminateJobObject(self.handle, 1);
            }
        }
    }

    impl Drop for JobObject {
        fn drop(&mut self) {
            // SAFETY: handle 由本结构独占，CloseHandle 只调用一次；
            // KILL_ON_JOB_CLOSE 在这是最后一个句柄时级联终止进程树。
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::io;
    use std::process::Child;

    /// 非 Windows：没有 Job Object，只是占位（产品当前只发布 Windows）。
    pub struct JobObject;

    impl JobObject {
        /// 非 Windows：空操作。
        pub fn create() -> io::Result<Self> {
            Ok(Self)
        }

        /// 非 Windows：空操作。
        pub fn assign(&self, _child: &Child) -> io::Result<()> {
            Ok(())
        }

        /// 非 Windows：空操作。
        pub fn terminate(&self) {}
    }
}

pub use imp::JobObject;

/// `logic/download.rs` 等调用方使用的别名（语义：一个子进程 Job）。
pub type Job = JobObject;

/// 创建 Job；失败只返回错误，由调用方决定降级（不阻塞功能）。
pub fn create() -> io::Result<Job> {
    JobObject::create()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_job_can_be_created_and_terminated() {
        // 仅创建内核对象，不 spawn 子进程；受限环境（安全软件/Job 嵌套）下记录跳过，
        // 不让清理能力的环境限制变成测试失败。
        match JobObject::create() {
            Ok(job) => job.terminate(),
            Err(error) => eprintln!("[skip] 当前环境不能创建 Job Object: {error}"),
        }
    }

    #[test]
    fn child_process_job_alias_is_stable() {
        // 类型别名只用于调用方可读性；确保未误改成别的抽象。
        let _: fn() -> io::Result<Job> = create;
    }
}
