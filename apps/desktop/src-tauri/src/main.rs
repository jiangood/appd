// No console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Started by the app as the shared core (`targets`).
    if let [flag, storage_root] = &std::env::args_os().skip(1).collect::<Vec<_>>()[..]
        && flag == appd_desktop::DAEMON_ARGUMENT
    {
        if let Err(message) = engine::remote::shared::run(storage_root.as_ref()) {
            eprintln!("appd: {message}");
            std::process::exit(1);
        }
        return;
    }
    appd_desktop::run();
}
