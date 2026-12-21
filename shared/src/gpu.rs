//! What a program tells the graphics stack before opening a window.

/// On Linux, the Vulkan loader opens every driver it finds, and the software ones (`llvmpipe`, which drags in
/// LLVM) are the heaviest: tens of megabytes and about 15 ms at every start. When the computer has a real GPU
/// they are left out. Without one (`/dev/dri/renderD*`, a virtual machine) they stay, as the only way to draw.
/// What the user has set in `VK_LOADER_DRIVERS_DISABLE` or `VK_ICD_FILENAMES` is respected.
///
/// Call it first thing in `main`, before any thread starts: it changes the environment.
pub fn lean_vulkan() {
    #[cfg(unix)]
    {
        let has_gpu = std::fs::read_dir("/dev/dri").is_ok_and(|dir| dir.flatten().any(|e| e.file_name().to_string_lossy().starts_with("renderD")));
        if has_gpu && std::env::var_os("VK_LOADER_DRIVERS_DISABLE").is_none() && std::env::var_os("VK_ICD_FILENAMES").is_none() {
            // SAFETY: nothing else is running yet.
            unsafe { std::env::set_var("VK_LOADER_DRIVERS_DISABLE", "*lvp*,*dzn*") };
        }
    }
}
