use std::env;
use std::fs;

pub(crate) fn is_wsl() -> bool {
    env::var_os("WSL_INTEROP").is_some()
        || env::var_os("WSL_DISTRO_NAME").is_some()
        || fs::read_to_string("/proc/sys/kernel/osrelease")
            .is_ok_and(|release| release_identifies_wsl(&release))
        || fs::read_to_string("/proc/version").is_ok_and(|version| release_identifies_wsl(&version))
}

fn release_identifies_wsl(value: &str) -> bool {
    value.to_ascii_lowercase().contains("microsoft")
}

#[cfg(test)]
mod tests {
    use super::release_identifies_wsl;

    #[test]
    fn recognizes_current_and_legacy_wsl_kernel_names() {
        assert!(release_identifies_wsl("6.18.33.2-microsoft-standard-WSL2"));
        assert!(release_identifies_wsl(
            "Linux version 4.4.0-19041-Microsoft"
        ));
        assert!(!release_identifies_wsl("6.8.0-ubuntu-generic"));
    }
}
