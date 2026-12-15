//! The Mac app in Rust (docs/mac-rust-app.md):
//!
//! ```text
//! couchjet                                    the library
//! couchjet <console address> <pairing file>   straight into a game, rp's pairing (~/.config/rp/<id>.regist)
//! couchjet --clip <file.h265>                 a looped clip, no console
//! ```

#[cfg(target_os = "macos")]
fn main() {
    use rp_app::mac::{Source, Target};
    // `-key value` pairs are Cocoa's own (a setting for this run only, NSArgumentDomain): left
    // to it.
    let mut args: Vec<String> = Vec::new();
    let mut all = std::env::args().skip(1);
    while let Some(a) = all.next() {
        if a.starts_with('-') && !a.starts_with("--") {
            all.next();
        } else {
            args.push(a);
        }
    }
    let target = || -> Result<Option<Target>, String> {
        match args.as_slice() {
            [] => Ok(None),
            [flag, path] if flag == "--clip" => {
                Ok(Some(Target { source: Source::Clip(path.into()), name: "Clip".into(), profile: Default::default() }))
            }
            [host, regist] => {
                let ip = host.parse().map_err(|e| format!("bad address {host}: {e}"))?;
                let regist = rp_playstation::RegistFile::load(regist.as_ref())?;
                Ok(Some(Target { source: Source::Console { host: ip, regist }, name: host.clone(), profile: Default::default() }))
            }
            _ => Err("usage: couchjet [<console address> <pairing file> | --clip <file.h265>]".into()),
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
