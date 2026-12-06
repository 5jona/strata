use super::*;

#[test]
fn validates_package_specs_and_blocks_shell_injection() {
    assert_eq!(
        validate_package_spec(ToolManagerKind::Mise, "ripgrep", true).expect("ripgrep"),
        "ripgrep"
    );
    assert_eq!(
        validate_package_spec(ToolManagerKind::Mise, "aqua:BurntSushi/ripgrep@14", true)
            .expect("aqua"),
        "aqua:BurntSushi/ripgrep@14"
    );
    assert_eq!(
        validate_package_spec(ToolManagerKind::Mise, "npm:@biomejs/biome@2", true)
            .expect("scoped npm"),
        "npm:@biomejs/biome@2"
    );
    assert_eq!(
        validate_package_spec(ToolManagerKind::Apt, "python3-dev", true).expect("apt"),
        "python3-dev"
    );
    assert_eq!(
        validate_package_spec(ToolManagerKind::Uv, "ruff==0.9.1", true).expect("uv"),
        "ruff==0.9.1"
    );

    for bad in [
        "",
        "--help",
        "-rf",
        "../evil",
        "jq; rm -rf /",
        "jq && id",
        "jq | cat",
        "jq$(whoami)",
        "jq\nid",
        "jq `id`",
    ] {
        assert!(validate_package_spec(ToolManagerKind::Mise, bad, true).is_err());
        assert!(validate_package_spec(ToolManagerKind::Apt, bad, true).is_err());
    }
}

#[test]
fn allows_standard_linux_packages_and_protects_core_runtime_uninstall() {
    for allowed in [
        "openssh-server",
        "openssh-server=1:9.6",
        "sudo",
        "policykit-1",
        "systemd",
    ] {
        assert!(
            validate_package_spec(ToolManagerKind::Apt, allowed, true).is_ok(),
            "expected '{allowed}' to be installable"
        );
    }

    for protected in [
        "systemd",
        "openssh-server",
        "sudo",
        "iproute2",
        "ca-certificates",
    ] {
        let err = validate_package_spec(ToolManagerKind::Apt, protected, false)
            .expect_err("must protect base package from uninstall");
        assert!(matches!(err, ToolValidationError::ForbiddenPackage(_, _)));
    }
}

#[test]
fn redacts_secrets_and_validates_urls() {
    assert_eq!(redact_secret(""), "");
    assert_eq!(redact_secret("short"), "****");
    assert_eq!(redact_secret("ghp_1234567890abcd"), "ghp_...abcd");
    assert!(validate_http_url("https://mirrors.tuna.tsinghua.edu.cn/ubuntu-ports").is_ok());
    assert!(validate_http_url("ftp://example.com").is_err());
    assert!(validate_http_url("https://example.com/$(id)").is_err());
    assert!(validate_token_secret("ghp_validToken_123").is_ok());
    assert!(validate_token_secret("bad token\n").is_err());
}
