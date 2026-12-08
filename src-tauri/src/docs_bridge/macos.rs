use std::{env, fs, io};

use super::{application_support, host_manifest, write_atomic, HostBrowser, HOST};

pub(super) fn register_host() -> io::Result<()> {
    let support = application_support()?;
    let exe = env::current_exe()?;
    let chromium = host_manifest(&exe, HostBrowser::Chromium)?;
    let firefox = host_manifest(&exe, HostBrowser::Firefox)?;
    let mut failed = 0;
    for (profile, host_root, manifest) in [
        ("Google/Chrome", "Google/Chrome", &chromium),
        ("Google/Chrome Beta", "Google/Chrome Beta", &chromium),
        ("Chromium", "Chromium", &chromium),
        ("Microsoft Edge", "Microsoft Edge", &chromium),
        (
            "BraveSoftware/Brave-Browser",
            "BraveSoftware/Brave-Browser",
            &chromium,
        ),
        // All Firefox channels use Mozilla's host directory.
        ("Firefox", "Mozilla", &firefox),
    ] {
        if !support.join(profile).is_dir() {
            continue;
        }
        let hosts = support.join(host_root).join("NativeMessagingHosts");
        let path = hosts.join(format!("{HOST}.json"));
        if fs::read(&path).ok().as_deref() == Some(manifest.as_slice()) {
            continue;
        }
        if fs::create_dir_all(&hosts)
            .and_then(|_| write_atomic(&path, manifest))
            .is_err()
        {
            failed += 1;
        }
    }
    if failed > 0 {
        log!("[emendo] docs-host-registration-failed count={failed}");
    }
    Ok(())
}
