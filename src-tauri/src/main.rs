#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(feature = "emulator-driver")]
compile_error!(
    "emulator-driver is a library feature for the root host test tool, not an installer build"
);

fn main() {
    voboost_installer_lib::run()
}
