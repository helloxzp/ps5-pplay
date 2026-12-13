//! The stream window in Rust (phase 0 of docs/mac-rust-app.md):
//!
//! ```text
//! couchjet <console address> <pairing file>   rp's pairing (~/.config/rp/<id>.regist)
//! couchjet --clip <file.h265>                 a looped clip, no console
//! ```

#[cfg(target_os = "macos")]
fn main() {
    use rp_app::mac::{Source, Target};
    let args: Vec<String> = std::env::args().skip(1).collect();
    let target = || -> Result<Target, String> {
        match args.as_slice() {
            [flag, path] if flag == "--clip" => Ok(Target { source: Source::Clip(path.into()), name: "Clip".into() }),
            [host, regist] => {
                let ip = host.parse().map_err(|e| format!("bad address {host}: {e}"))?;
                let regist = rp_core::RegistFile::load(regist.as_ref())?;
                Ok(Target { source: Source::Console { host: ip, regist }, name: host.clone() })
            }
            _ => Err("usage: couchjet <console address> <pairing file> | couchjet --clip <file.h265>".into()),
        }
    };
    if let Err(e) = target().and_then(rp_app::mac::run) {
        eprintln!("couchjet: {e}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("couchjet: the Rust app runs on the Mac only so far");
    std::process::exit(1);
}
