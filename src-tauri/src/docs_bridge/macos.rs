use std::{env, fs, io};

use super::{application_support, host_manifest, write_atomic, HOST};

pub(super) fn register_host() -> io::Result<()> {
    let support = application_support()?;
    let manifest = host_manifest(&env::current_exe()?)?;
    let mut failed = 0;
    for browser in [
        "Google/Chrome",
        "Google/Chrome Beta",
        "Chromium",
        "Microsoft Edge",
        "BraveSoftware/Brave-Browser",
    ] {
        let directory = support.join(browser);
        if !directory.is_dir() {
            continue;
        }
        let hosts = directory.join("NativeMessagingHosts");
        let path = hosts.join(format!("{HOST}.json"));
        if fs::read(&path).ok().as_deref() == Some(&manifest) {
            continue;
        }
        if fs::create_dir_all(&hosts)
            .and_then(|_| write_atomic(&path, &manifest))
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
