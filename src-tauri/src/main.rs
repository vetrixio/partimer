// No console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `partimer status|start|stop|…`: answer and exit without starting the app (and without
    // touching the single-instance check, so the running app is not brought forward).
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args
        .first()
        .is_some_and(|a| partimer_core::control::cli::is_cli_command(a))
    {
        partimer_lib::platform::attach_parent_console();
        std::process::exit(partimer_core::control::cli::main(args));
    }
    // SAFETY: before any other thread exists (the command-line path above starts none).
    unsafe {
        partimer_lib::platform::prefer_x11_backend();
        partimer_lib::platform::avoid_vmwgfx_frame_stall();
    }
    partimer_lib::run()
}
