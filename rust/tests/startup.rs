use std::process::Command;

#[test]
fn missing_paths_identify_the_setting_and_os_error() {
    for (setting, path) in [
        ("QLINKS_SOCKET", "/dev/null/http.sock"),
        ("QLINKS_DB_PASSWORD_FILE", "/dev/null/db_password"),
        ("QLINKS_EMAIL_PASSWORD_FILE", "/dev/null/smtp_password"),
    ] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_qlinks-edge"));
        cmd.env_clear().env(setting, path);
        if setting == "QLINKS_EMAIL_PASSWORD_FILE" {
            cmd.env("QLINKS_ADMINS", "admin@example.org")
                .env("QLINKS_EMAIL_HOST", "localhost")
                .env("QLINKS_EMAIL_HOST_USER", "test");
        }

        let output = cmd.output().unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        for expected in [setting, path, "os error"] {
            assert!(stderr.contains(expected), "{stderr}");
        }
    }
}
