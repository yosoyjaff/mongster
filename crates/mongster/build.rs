//! Embeds the application icon in the Windows executable: the window, the
//! taskbar and Explorer all read it from the binary's resources (GPUI loads
//! resource ID 1). Linux takes its icon from the `.desktop` entry and macOS
//! from the `.app` bundle, so on those targets there is nothing to embed.
use std::{env, path::PathBuf};

mod dependency_guard;

fn main() {
    println!("cargo:rerun-if-changed=assets/app-icon/app.mongster.rc");
    println!("cargo:rerun-if-changed=assets/app-icon/app.mongster.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/app-icon/app.mongster.rc", embed_resource::NONE)
            .manifest_required()
            .expect("Windows app icon resource compilation failed");
    }
    dependency_guard::check(&PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()));
}
